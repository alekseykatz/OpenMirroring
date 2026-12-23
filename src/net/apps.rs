//! The apps of the phone: their names and icons, and opening them. A task of its own, so that a recording being saved
//! never holds up the search.
use std::collections::{HashMap, HashSet, VecDeque};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use idevice::IdeviceError;
use idevice::core_device::AppServiceClient;
use idevice::springboardservices::SpringBoardServicesClient;
use idevice::xpc::XPCObject;
use tokio::sync::Notify;
use tokio::sync::mpsc::Receiver;
use tokio::task::JoinSet;

use super::core::{Service, dict};
use super::phone::{Phone, Wire};
use super::session::{Event, Events};
use super::{Res, within};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct App {
    pub id: String,
    /// As on the home screen of the phone.
    pub name: String,
    /// Another name, often the English one; may be the same.
    pub other: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    List,
    /// Is in sight now, so it goes first. The others come by themselves.
    Icon(String),
    Open(String),
}

/// Connections that fetch icons at the same time. Only the spare ones also fetch what is not in sight yet.
const WORKERS: usize = 5;
const SPARE: usize = 3;

/// Which icons are still to be fetched.
#[derive(Default)]
struct Wanted {
    /// In sight now, the most urgent one last.
    soon: Vec<String>,
    later: VecDeque<String>,
    /// Fetched already or being fetched.
    taken: HashSet<String>,
    tries: HashMap<String, u32>,
}

impl Wanted {
    fn show(&mut self, id: String) {
        if !self.taken.contains(&id) {
            self.soon.retain(|other| *other != id);
            self.soon.push(id);
        }
    }

    fn add(&mut self, ids: impl Iterator<Item = String>) {
        for id in ids {
            if !self.taken.contains(&id) && !self.later.contains(&id) {
                self.later.push_back(id);
            }
        }
    }

    fn take(&mut self, spare: bool) -> Option<String> {
        while let Some(id) = self.soon.pop().or_else(|| if spare { self.later.pop_front() } else { None }) {
            if self.taken.insert(id.clone()) {
                return Some(id);
            }
        }
        None
    }

    /// The connection failed. True when the icon will be asked for once more.
    fn again(&mut self, id: &str) -> bool {
        let tries = self.tries.entry(id.into()).or_default();
        *tries += 1;
        let again = *tries < 3;
        if again {
            self.taken.remove(id);
            self.later.push_back(id.into());
        }
        again
    }
}

#[derive(Default)]
struct Icons {
    wanted: Mutex<Wanted>,
    bell: Notify,
}

impl Icons {
    fn change(&self, change: impl FnOnce(&mut Wanted)) {
        change(&mut self.wanted.lock().unwrap());
        self.bell.notify_waiters();
    }

    async fn next(&self, spare: bool) -> String {
        loop {
            let mut bell = pin!(self.bell.notified());
            // From here on nothing that is added gets missed.
            bell.as_mut().enable();
            let next = self.wanted.lock().unwrap().take(spare);
            match next {
                Some(id) => return id,
                None => bell.await,
            }
        }
    }

    /// Fetches icons over a connection of its own, for as long as the session lasts.
    async fn fetch(self: Arc<Self>, phone: Phone, events: Events, spare: bool) {
        let mut board: Option<SpringBoardServicesClient> = None;
        loop {
            let id = self.next(spare).await;
            let icon = within(5.0, async {
                if board.is_none() {
                    board = Some(phone.client().await?);
                }
                match board.as_mut().expect("opened above").get_icon_pngdata(id.clone()).await {
                    // The phone has answered: this app has no icon.
                    Err(IdeviceError::UnexpectedResponse(_)) => Ok(Vec::new()),
                    icon => Ok(icon?),
                }
            }).await;
            match icon {
                Ok(icon) => events(Event::Icon(id, icon)),
                Err(fail) => {
                    crate::log!("apps", "icon: {}", fail.short());
                    board = None;
                    let mut again = false;
                    self.change(|wanted| again = wanted.again(&id));
                    if !again {
                        events(Event::Icon(id, Vec::new()));
                    }
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
            }
        }
    }
}

pub struct Apps {
    phone: Phone,
}

impl Apps {
    pub fn new(phone: Phone) -> Self {
        Apps { phone }
    }

    pub async fn run(self, mut asked: Receiver<Ask>, events: Events) {
        // Everything in here ends together with this task.
        let mut tasks = JoinSet::new();
        let icons = Arc::new(Icons::default());
        for i in 0..WORKERS {
            tasks.spawn(icons.clone().fetch(self.phone.clone(), events.clone(), i < SPARE));
        }
        let listing = Arc::new(AtomicBool::new(false));
        while let Some(ask) = asked.recv().await {
            while tasks.try_join_next().is_some() {}
            let (phone, events, icons, listing) = (self.phone.clone(), events.clone(), icons.clone(), listing.clone());
            match ask {
                Ask::Icon(id) => icons.change(|wanted| wanted.show(id)),
                Ask::List if listing.swap(true, Relaxed) => {}
                Ask::List => {
                    tasks.spawn(async move {
                        let found = within(20.0, list(&phone)).await;
                        listing.store(false, Relaxed);
                        match found {
                            Ok(apps) => {
                                let ids: Vec<_> = apps.iter().map(|app| app.id.clone()).collect();
                                events(Event::Apps(Some(apps)));
                                icons.change(|wanted| wanted.add(ids.into_iter()));
                            }
                            Err(fail) => {
                                crate::log!("apps", "list: {}", fail.short());
                                events(Event::Apps(None));
                            }
                        }
                    });
                }
                Ask::Open(id) => {
                    tasks.spawn(async move {
                        let opened = within(15.0, open(&phone, &id)).await;
                        if let Err(fail) = &opened {
                            crate::log!("apps", "open: {}", fail.short());
                        }
                        events(Event::Opened(opened.is_ok()));
                    });
                }
            }
        }
    }
}

async fn list(phone: &Phone) -> Res<Vec<App>> {
    let yes = XPCObject::Bool(true);
    let no = || XPCObject::Bool(false);
    let input = dict([
        ("includeAppClips", no()), ("includeRemovableApps", yes.clone()), ("includeHiddenApps", no()),
        ("includeInternalApps", no()), ("includeDefaultApps", yes), ("includeAppGroupIdentifiers", no()),
        ("includeContainerPaths", no()), ("requireContainerAccess", no()),
    ]);
    // The home screen knows the names in the language of the phone. The list is useful without them, too.
    let home = within(6.0, async {
        let mut board: SpringBoardServicesClient = phone.client().await?;
        Ok(board.get_icon_state(Some("2")).await?)
    });
    let list = async {
        let mut service = Service::open(phone, "com.apple.coredevice.appservice").await?;
        service.ask("listapps", input, None).await
    };
    let (home, reply) = tokio::join!(home, list);
    let mut names = HashMap::new();
    match home {
        Ok(state) => collect(&state, &mut names, 0),
        Err(fail) => crate::log!("apps", "home screen: {}", fail.short()),
    }
    let apps = merge(&reply?, &names);
    crate::log!("apps", "{} apps, {} on the home screen", apps.len(), names.len());
    Ok(apps)
}

async fn open(phone: &Phone, id: &str) -> Res<()> {
    let mut client: AppServiceClient<Wire> = phone.client().await?;
    client.launch_application(id, &[], false, false, None, None, None).await?;
    Ok(())
}

/// The apps of Apple. The phone lists them together with its hidden services, which nobody opens, so of everything
/// from Apple only these are shown, and what is on the home screen.
const KNOWN: [&str; 60] = ["com.apple.AppStore", "com.apple.Bridge", "com.apple.DocumentsApp", "com.apple.Fitness",
    "com.apple.GenerativePlaygroundApp", "com.apple.Health", "com.apple.Home", "com.apple.Keynote", "com.apple.Magnifier",
    "com.apple.Maps", "com.apple.MobileAddressBook", "com.apple.MobileSMS", "com.apple.MobileStore", "com.apple.Music",
    "com.apple.Numbers", "com.apple.Pages", "com.apple.Passbook", "com.apple.Passwords", "com.apple.Preferences",
    "com.apple.Preview", "com.apple.TestFlight", "com.apple.Translate", "com.apple.VoiceMemos",
    "com.apple.airport.mobileairportutility", "com.apple.calculator", "com.apple.camera", "com.apple.clips",
    "com.apple.compass", "com.apple.configurator.mobile", "com.apple.facetime", "com.apple.findmy", "com.apple.freeform",
    "com.apple.games", "com.apple.iBooks", "com.apple.iMovie", "com.apple.journal", "com.apple.measure",
    "com.apple.mobilecal", "com.apple.mobilegarageband", "com.apple.mobilemail", "com.apple.mobilenotes",
    "com.apple.mobilephone", "com.apple.mobilesafari", "com.apple.mobileslideshow", "com.apple.mobiletimer",
    "com.apple.music.classical", "com.apple.news", "com.apple.podcasts", "com.apple.reminders", "com.apple.rooms",
    "com.apple.shortcuts", "com.apple.sidecar.remote", "com.apple.sports", "com.apple.stocks", "com.apple.store.Jolly",
    "com.apple.supportapp", "com.apple.tips", "com.apple.tv", "com.apple.weather", "com.apple.shazam"];
/// Finds the names in the pages and folders of the home screen.
fn collect(value: &plist::Value, names: &mut HashMap<String, String>, depth: u32) {
    if depth > 12 {
        return;
    }
    if let Some(list) = value.as_array() {
        list.iter().for_each(|v| collect(v, names, depth + 1));
    } else if let Some(entry) = value.as_dictionary() {
        let text = |key: &str| entry.get(key).and_then(|v| v.as_string()).filter(|v| !v.is_empty());
        if let (Some(id), Some(name)) = (text("bundleIdentifier").or(text("displayIdentifier")), text("displayName")) {
            names.insert(id.into(), name.into());
        }
        entry.values().filter(|v| v.as_array().is_some()).for_each(|v| collect(v, names, depth + 1));
    }
}

fn merge(reply: &plist::Value, names: &HashMap<String, String>) -> Vec<App> {
    let clean = |name: &str| name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect::<String>();
    let mut apps: Vec<App> = reply.as_array().into_iter().flatten().filter_map(|entry| {
        let entry = entry.as_dictionary()?;
        let flag = |key: &str| entry.get(key).and_then(|v| v.as_boolean()).unwrap_or(false);
        let id = entry.get("bundleIdentifier")?.as_string()?;
        let other = clean(entry.get("name").and_then(|v| v.as_string()).unwrap_or(id));
        let known = names.get(id).map(|n| clean(n));
        let hidden = flag("isHidden") || flag("isInternal") || flag("isAppClip");
        let apple = flag("isFirstParty") || id.starts_with("com.apple.");
        if if apple { !KNOWN.contains(&id) && (hidden || known.is_none()) } else { hidden && known.is_none() } {
            return None;
        }
        Some(App { id: id.into(), name: known.unwrap_or_else(|| other.clone()), other })
    }).collect();
    apps.sort_by_cached_key(|app| app.name.to_lowercase());
    apps.dedup_by(|a, b| a.id == b.id);
    apps
}
