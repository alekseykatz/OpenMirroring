//! Files for the phone: they are put on its clipboard as they are, then the app on its screen can paste them.
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::task::{Context, Poll};
use std::time::Duration;

use idevice::RemoteXpcClient;
use idevice::core_device::GENERAL_PASTEBOARD;
use idevice::xpc::XPCObject;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use super::clipboard::Clipboard;
use super::core::{dict, text};
use super::grab::KINDS;
use super::phone::Wire;
use super::{Fail, Res, within};

const SERVICE: &str = "com.apple.coredevice.pasteboardservice";
/// Everything is held in memory here and on the phone.
const MOST: u64 = 200 << 20;

/// What the phone calls this kind of file.
fn kind(path: &Path) -> &'static str {
    let ending = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let ending = match ending.as_str() {
        "jpeg" | "jpe" | "jfif" => "jpg",
        "tiff" => "tif",
        "qt" => "mov",
        "bmp" => return "com.microsoft.bmp",
        other => other,
    };
    KINDS.iter().find(|(_, known)| *known == ending).map_or("public.data", |(kind, _)| kind)
}

/// Counts what goes to the phone. It is taken only as fast as the phone reads it.
#[derive(Debug)]
struct Counted {
    wire: Wire,
    sent: Arc<AtomicUsize>,
}

impl AsyncRead for Counted {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buffer: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.wire).poll_read(cx, buffer)
    }
}

impl AsyncWrite for Counted {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        let taken = Pin::new(&mut self.wire).poll_write(cx, data);
        if let Poll::Ready(Ok(count)) = &taken {
            self.sent.fetch_add(*count, Relaxed);
        }
        taken
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.wire).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.wire).poll_shutdown(cx)
    }
}

/// One file in every form that it is offered in, its own one first.
type Forms = Vec<(&'static str, Vec<u8>)>;

/// Messengers take only the usual kinds of pictures from the clipboard, so the others come as PNG as well.
fn forms(kind: &'static str, data: Vec<u8>) -> Forms {
    let mut more = None;
    if ["public.heic", "public.heif", "public.tiff", "org.webmproject.webp", "com.microsoft.bmp"].contains(&kind) {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        more = crate::board::decode(&data).and_then(|pixels| pixels.prepare()).ok().map(|image| ("public.png", image.png));
    }
    std::iter::once((kind, data)).chain(more).collect()
}

fn message(files: Vec<Forms>) -> XPCObject {
    let items = files.into_iter().map(|forms| dict([
        ("types", XPCObject::Array(forms.iter().map(|(kind, _)| text(kind)).collect())),
        ("data", XPCObject::Dictionary(forms.into_iter()
            .map(|(kind, data)| (kind.to_string(), dict([("data", XPCObject::Data(data))]))).collect())),
    ])).collect();
    dict([
        ("command", text("SET")),
        ("pasteboardName", text(GENERAL_PASTEBOARD)),
        ("items", XPCObject::Array(items)),
        ("sourceMetadata", XPCObject::Null),
    ])
}

fn read(paths: &[PathBuf]) -> Res<Vec<Forms>> {
    let mut size = 0;
    for path in paths {
        size += std::fs::metadata(path)?.len();
    }
    if size > MOST {
        return Err(Fail::Text("Слишком много за раз. Можно до 200 МБ"));
    }
    paths.iter().map(|path| Ok(forms(kind(path), std::fs::read(path)?))).collect()
}

impl Clipboard {
    /// Replaces the phone's clipboard with these files.
    pub async fn give(&self, paths: Vec<PathBuf>) -> Res<()> {
        let count = paths.len();
        // A file may lie in the cloud and take its time.
        let files = tokio::task::spawn_blocking(move || read(&paths)).await
            .map_err(|_| Fail::Link(-981, "reading stopped".into()))??;
        let size: usize = files.iter().map(|forms| forms[0].1.len()).sum();
        let all: usize = files.iter().flatten().map(|(_, data)| data.len()).sum();
        let before = self.changes().await;
        let sent = Arc::new(AtomicUsize::new(0));
        let work = within(240.0, async {
            let wire = Counted { wire: self.phone.open(SERVICE).await?, sent: sent.clone() };
            let mut wire = RemoteXpcClient::new(wire).await?;
            wire.do_handshake().await?;
            wire.send_object(message(files), true).await?;
            wire.recv().await?;
            Ok(())
        });
        let told = async {
            loop {
                tokio::time::sleep(Duration::from_millis(150)).await;
                self.tell((0, 1), sent.load(Relaxed), all);
            }
        };
        tokio::select! {
            result = work => result?,
            () = told => {}
        }
        let after = self.changes().await;
        self.mine(after);
        let accepted = before.is_none() || after != before;
        crate::log!("give", "{count} files, {} KB, accepted: {accepted}", size / 1024);
        if accepted { Ok(()) } else { Err(Fail::Text("iPhone не принял файл")) }
    }
}
