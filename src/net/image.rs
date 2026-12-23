//! Apple's developer image, which holds the service that sends the screen. The iPhone keeps it after the first
//! time. Apple's server signs it for this very phone.
use std::path::{Path, PathBuf};

use idevice::cryptexd::{Cryptex1Assets, install_ddi};
use idevice::mobile_image_mounter::ImageMounter;

use super::phone::Phone;
use super::{Fail, Res};

pub const DISPLAY: &str = "com.apple.coredevice.displayservice";
const BUILD: &str = "27C47";
const HOST: &str = "raw.githubusercontent.com";
const LIMIT: usize = 512 * 1024 * 1024;

pub async fn ensure(phone: &Phone) -> Res<()> {
    if phone.offers(DISPLAY) {
        return Ok(());
    }
    crate::log!("net", "installing the developer image");
    if phone.version() >= (27, 0) {
        cryptex(phone).await?;
    } else {
        personalized(phone).await?;
    }
    phone.refresh().await?;
    if phone.offers(DISPLAY) { Ok(()) } else { Err(Fail::Link(-993, "the image brought no display service".into())) }
}

/// Downloads the files that are missing. The manifest comes last: with it the folder is complete.
async fn download(folder: PathBuf, remote: &'static str, files: Vec<(&'static str, String)>) -> Res<()> {
    let task = tokio::task::spawn_blocking(move || {
        for (name, local) in files {
            let path = format!("/doronz88/DeveloperDiskImage/ddi-{BUILD}/PersonalizedImages/{remote}/{name}");
            let data = super::http::get(HOST, &path, LIMIT).map_err(|e| Fail::Link(e.code().0, e.message()))?;
            let target = folder.join(local);
            std::fs::create_dir_all(target.parent().unwrap_or(&folder))?;
            std::fs::write(target, data)?;
        }
        Ok(())
    });
    task.await.map_err(|e| Fail::Link(-992, e.to_string()))?
}

fn complete(folder: &Path) -> bool {
    let manifest = plist::Value::from_file(folder.join("BuildManifest.plist")).ok();
    manifest.as_ref()
        .and_then(|m| m.as_dictionary())
        .and_then(|m| m.get("ProductBuildVersion"))
        .and_then(|v| v.as_string()) == Some(BUILD)
}

async fn cryptex(phone: &Phone) -> Res<()> {
    let folder = crate::paths::phone_dir().join("Xcode_iOS_DDI_Cryptex");
    if !complete(&folder) {
        // The manifest names the place of every file, so read it first and store it last.
        let temp = crate::paths::phone_dir().join("Xcode_iOS_DDI_Cryptex.new");
        download(temp.clone(), "Xcode_iOS_DDI_Cryptex", vec![("BuildManifest.plist", "BuildManifest.plist".into())])
            .await?;
        let wrong = || Fail::Link(-991, "unexpected image manifest".into());
        let manifest = plist::Value::from_file(temp.join("BuildManifest.plist")).map_err(|_| wrong())?;
        let manifest = manifest.as_dictionary().ok_or_else(wrong)?;
        let parts = idevice::tss::select_cryptex_build_identity(manifest)?;
        let parts = parts.get("Manifest").and_then(|m| m.as_dictionary()).ok_or_else(wrong)?;
        let mut files = Vec::new();
        for (key, name) in [
            ("Cryptex1,GenericDmg", "Image.dmg"),
            ("Cryptex1,GenericTrustCache", "Image.dmg.trustcache"),
            ("Cryptex1,CryptexInfoPlist", "Image.dmg.cryptex_info"),
            ("Cryptex1,GenericVolume", "Image.dmg.root_hash"),
        ] {
            let local = parts.get(key).and_then(|p| p.as_dictionary())
                .and_then(|p| p.get("Info")).and_then(|i| i.as_dictionary())
                .and_then(|i| i.get("Path")).and_then(|p| p.as_string()).ok_or_else(wrong)?;
            if !plain(local) {
                return Err(wrong());
            }
            files.push((name, local.to_string()));
        }
        files.push(("BuildManifest.plist", "BuildManifest.plist".into()));
        download(folder.clone(), "Xcode_iOS_DDI_Cryptex", files).await?;
        let _ = std::fs::remove_dir_all(temp);
    }
    let assets = Cryptex1Assets::load(&folder).await?;
    let mut list = phone.handshake().await?;
    install_ddi(&mut phone.adapter(), &mut list, &assets).await?;
    Ok(())
}

/// The path comes from a downloaded file: it must stay inside our folder.
fn plain(path: &str) -> bool {
    !path.is_empty() && !path.contains(['\\', ':'])
        && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

async fn personalized(phone: &Phone) -> Res<()> {
    let folder = crate::paths::phone_dir().join("Xcode_iOS_DDI_Personalized");
    if !complete(&folder) {
        let files = ["Image.dmg", "Image.dmg.trustcache", "BuildManifest.plist"];
        download(folder.clone(), "Xcode_iOS_DDI_Personalized", files.map(|f| (f, f.to_string())).to_vec()).await?;
    }
    let read = |name: &str| std::fs::read(folder.join(name));
    let (image, cache, manifest) = (read("Image.dmg")?, read("Image.dmg.trustcache")?, read("BuildManifest.plist")?);
    let ecid = phone.property("UniqueChipID").and_then(|v| v.as_unsigned_integer())
        .ok_or_else(|| Fail::Link(-990, "no chip number".into()))?;
    let mut list = phone.handshake().await?;
    let mut mounter: ImageMounter = phone.client().await?;
    mounter.mount_personalized_rsd(&mut phone.adapter(), &mut list, image, cache, &manifest, None, ecid).await?;
    Ok(())
}
