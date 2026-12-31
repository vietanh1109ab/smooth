//! Notifications that other apps show.
use crate::sqlite::Db;
use crate::Post;
use smooth_core::looks::{Asks, Looks};
use smooth_core::toast::{asks, click_named, face, lines, session, source, tag_words, Click, Face};
use std::collections::HashSet;
use std::ffi::CStr;
use std::fs::File;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime};
use windows::core::*;
use windows::Win32::System::Com::{CoAllowSetForegroundWindow, CoCreateInstance, CLSCTX_LOCAL_SERVER};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::UI::Notifications::INotificationActivationCallback;
use windows::UI::Notifications::Management::*;
use windows::UI::Notifications::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub aumid: String,
    pub title: String,
    pub body: String,
    /// Seconds since 1970, UTC.
    pub at: i64,
    pub face: Option<Face>,
    pub click: Option<Click>,
    /// The website, when a browser passes on what one of them says.
    pub source: Option<String>,
    /// The tray icon it came with, whose program wants to know about a click.
    pub tray: Option<crate::tray::Icon>,
    /// It waits for an answer, which only the banner of Windows can take.
    pub asks: bool,
}
impl Note {
    /// The program, and the website if there is one.
    pub fn whole_sender(&self) -> String {
        self.source.as_ref().map_or_else(|| self.app.clone(), |s| format!("{} · {s}", self.app))
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Windows does not let us read them.
    Denied,
    /// Everything there is, and which of it is new.
    All(Vec<Note>, Vec<u32>),
}
#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Look,
    Remove(u32),
    Clear,
    /// The end of it. Without this it goes on, even when nobody can ask for anything any more.
    Stop,
}

/// How long to wait before looking again. Windows could tell when something is written to that folder, but does so many
/// seconds late or not at all while it keeps the list open, so somebody has to go and see.
pub(crate) const TURN: Duration = Duration::from_millis(1500);

/// Windows counts tenths of a microsecond since 1601.
pub(crate) const SECOND: i64 = 10_000_000;
pub(crate) const EPOCH: i64 = 11_644_473_600;

/// The list that Windows itself keeps.
pub(crate) fn database() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\Windows\Notifications\wpndatabase.db"))
}
pub(crate) type Stamp = (u64, SystemTime);
/// Changes whenever a notification comes or goes, and costs next to nothing to ask for. The time in the
/// folder lags behind, only an open file tells the real one.
pub(crate) fn stamp() -> Option<(Stamp, Option<Stamp>)> {
    let of = |p: PathBuf| {
        let m = File::open(p).ok()?.metadata().ok()?;
        Some((m.len(), m.modified().ok()?))
    };
    let db = database()?;
    // New entries go to a second file first, which is not always there.
    Some((of(db.clone())?, of(db.with_extension("db-wal"))))
}

/// Read them from the list that Windows itself keeps. Asking for it makes Windows write that list anew, many megabytes
/// when it is long, and the official way to the words of a notification brings some builds of Windows 11 down, along with
/// whoever asked, as soon as there are three of them. It also leaves out the pictures. `None` when the list cannot be
/// read or looks different than expected. `known` are those from the last time.
fn read(known: &[Note]) -> Option<Vec<Note>> {
    notes(&Db::open(&database()?)?, crate::util::now(), crate::privacy::boot() as i64, known)
}
fn notes(db: &Db, now: i64, booted: i64, known: &[Note]) -> Option<Vec<Note>> {
    // One that has run out stays there for a while. Some are only good until Windows starts anew.
    const ALL: &CStr = c"SELECT n.Id, n.Payload, h.PrimaryId, n.ArrivalTime, CASE WHEN n.ExpiresOnReboot IN (1, 'TRUE') THEN n.BootId END, n.\"Group\", n.Tag FROM Notification n JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Type = 'toast' AND (coalesce(n.ExpiryTime, 0) = 0 OR n.ExpiryTime > ?1)";
    // What the sender gave apart from the text, which then only says `{name}` in that place.
    const VALUES: &CStr = c"SELECT Key, Value FROM NotificationData WHERE NotificationId = ?1";
    let mut out = vec![];
    for row in db.rows(ALL, (now + EPOCH) * SECOND)? {
        let [id, xml, sender, at, boot, group, tag] = <[String; 7]>::try_from(row).ok()?;
        // The clock may have been set a little since then.
        if boot.parse::<i64>().is_ok_and(|b| b != 0 && b.saturating_add(300 * SECOND) < booted) {
            continue;
        }
        let id: u32 = id.parse().ok()?;
        // Without that table there is still the text.
        let values = if xml.contains('{') { db.rows(VALUES, id as i64).unwrap_or_default() } else { vec![] };
        let values: Vec<(String, String)> = values.into_iter().filter_map(|r| <[String; 2]>::try_from(r).ok()).map(|[k, v]| (k, v)).collect();
        let mut lines = lines(&xml, &values);
        let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
        out.push(Note {
            id,
            app: known.iter().find(|n| n.aumid == sender).map_or_else(|| crate::apps::sender_name(&sender), |n| n.app.clone()),
            click: session(&sender, &group).map(Click::Open).or_else(|| click_named(&xml, &tag)),
            aumid: sender,
            title,
            body: lines.join("\n"),
            at: at.parse::<i64>().unwrap_or(0) / SECOND - EPOCH,
            face: face(&xml),
            source: source(&xml, &values),
            asks: asks(&xml),
            tray: None,
        });
    }
    Some(out)
}
/// The official way, in case the other one stops working.
fn ask(n: &UserNotification) -> Result<Note> {
    // Windows does not say who sent it when the program was not installed as a package.
    let info = n.AppInfo().ok();
    let mut lines = vec![];
    for b in n.Notification()?.Visual()?.Bindings()? {
        for t in b.GetTextElements()? {
            let t = t.Text()?.to_string();
            if !t.trim().is_empty() {
                lines.push(t.trim().to_string());
            }
        }
    }
    let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
    Ok(Note {
        id: n.Id()?,
        app: info.as_ref().and_then(|i| i.DisplayInfo().ok()?.DisplayName().ok()).map(|s| s.to_string()).unwrap_or_default(),
        aumid: info.and_then(|i| i.AppUserModelId().ok()).map(|s| s.to_string()).unwrap_or_default(),
        title,
        body: lines.join("\n"),
        at: n.CreationTime()?.UniversalTime / SECOND - EPOCH,
        face: None,
        click: None,
        source: None,
        // There is no telling, so Windows had better show it.
        asks: true,
        tray: None,
    })
}

/// Tell a program which of its notifications was clicked, so that it can go to the right place, as the banners of Windows
/// do. It is started if it does not run. `false` when it named nobody to tell, or would not know what is meant.
pub fn clicked(aumid: &str, click: &Click) -> bool {
    let Some(class) = crate::apps::listener(aumid) else { return false };
    let words = match click {
        Click::Tell(words) => words.clone(),
        Click::Named(tag) if by_name(&class) => tag_words(tag).unwrap_or_default(),
        _ => return false,
    };
    !words.is_empty() && tell(&class, aumid, &words).is_ok()
}
/// Whether this class goes by the names of notifications. Electron writes this about each that it registers.
fn by_name(class: &GUID) -> bool {
    crate::util::reg_text(HKEY_CURRENT_USER, &format!(r"Software\Classes\CLSID\{{{class:?}}}"), "").is_some_and(|name| name == "Electron Notification Activator")
}
fn tell(class: &GUID, aumid: &str, words: &str) -> Result<()> {
    unsafe {
        let who: INotificationActivationCallback = CoCreateInstance(class, None, CLSCTX_LOCAL_SERVER)?;
        // It may come to the front.
        let _ = CoAllowSetForegroundWindow(&who, None);
        who.Activate(&HSTRING::from(aumid), &HSTRING::from(words), &[])
    }
}

/// How soon after arrival a disappeared notification counts as withdrawn rather than read.
const WITHDRAWN_WITHIN: i64 = 30;
/// Kept notifications older than this are dropped.
const KEEP_AGE: i64 = 3 * 86_400;
/// Maximum number of withdrawn notifications kept in memory, oldest dropped first.
const KEEP_LIMIT: usize = 50;

fn same_sender(a: &Note, b: &Note) -> bool {
    a.source == b.source && if !a.aumid.is_empty() || !b.aumid.is_empty() { a.aumid == b.aumid } else { !a.app.is_empty() && a.app == b.app }
}

/// Tracks what Windows currently holds, what it withdrew right away, and what the user dismissed.
/// Removing or clearing through the listener does not always take: Windows keeps handing the same
/// ones back, so dismissed ids stay held out until Windows drops them for good.
#[derive(Default)]
struct Inbox {
    /// What Windows listed on the last look, without dismissed ones. `None` before the first look.
    live: Option<Vec<Note>>,
    /// Withdrawn soon after arrival, newest first.
    kept: Vec<Note>,
    /// Ids the user removed or cleared, held out until Windows stops listing them.
    gone: HashSet<u32>,
}

impl Inbox {
    fn has_expired(&self, now: i64) -> bool {
        self.kept.iter().any(|n| now.saturating_sub(n.at) > KEEP_AGE)
    }
    /// Dismiss one notification. Returns whether Windows may still hold it and should be asked to remove it.
    fn remove(&mut self, id: u32) -> bool {
        let was_kept = self.kept.iter().any(|n| n.id == id);
        self.kept.retain(|n| n.id != id);
        if !was_kept {
            self.gone.insert(id);
        }
        !was_kept
    }
    /// Drop all kept notifications and remember live ones until Windows drops them. Returns the live ids to remove.
    fn clear(&mut self) -> Vec<u32> {
        self.kept.clear();
        let ids: Vec<u32> = self.live.iter().flatten().map(|n| n.id).collect();
        self.gone.extend(ids.iter().copied());
        ids
    }
    /// What Windows was last seen holding, for when we skip asking it again.
    fn cached(&self) -> Option<(Vec<u32>, Vec<Note>)> {
        let live = self.live.clone()?;
        let present = live.iter().map(|n| n.id).chain(self.gone.iter().copied()).collect();
        Some((present, live))
    }
    /// Reconcile a look at Windows (`present`: all ids it listed, `live`: readable notes) at UTC `now`.
    /// Returns the combined list (newest first) and the ids of newly arrived notifications.
    fn update(&mut self, present: &[u32], mut live: Vec<Note>, now: i64) -> (Vec<Note>, Vec<u32>) {
        live.retain(|n| !n.title.is_empty() || !n.body.is_empty());
        // Leave out the ones the user got rid of, so a closed panel stays cleared.
        live.retain(|n| !self.gone.contains(&n.id));
        live.sort_by_key(|n| std::cmp::Reverse((n.at, n.id)));

        let live_ids: HashSet<u32> = live.iter().map(|n| n.id).collect();
        // What was there before we started is not news; kept ones are never announced again.
        let new: Vec<u32> = match &self.live {
            None => vec![],
            Some(prev) => live.iter().filter(|n| !prev.iter().any(|p| p.id == n.id)).map(|n| n.id).collect(),
        };

        let mut fresh_kept = vec![];
        if let Some(prev) = self.live.take() {
            for old in prev {
                if present.contains(&old.id) || live_ids.contains(&old.id) || self.gone.contains(&old.id) {
                    continue;
                }
                if now.saturating_sub(old.at) > WITHDRAWN_WITHIN {
                    continue;
                }
                // Progress, volume and similar updates swap in a newer note from the same sender in one look.
                let replaced = live.iter().any(|n| new.contains(&n.id) && same_sender(&old, n) && n.at >= old.at);
                if !replaced {
                    fresh_kept.push(old);
                }
            }
        }
        // Once Windows forgets a dismissed one, so do we, so a later notification may reuse its id.
        self.gone.retain(|id| present.contains(id));

        // A live notification supersedes any older kept one whose id Windows reused.
        self.kept.retain(|n| !live_ids.contains(&n.id));
        if !fresh_kept.is_empty() {
            // Put newly kept notes ahead of older ones so ties on `at` drop the oldest first.
            fresh_kept.extend(std::mem::take(&mut self.kept));
            self.kept = fresh_kept;
        }
        self.kept.retain(|n| now.saturating_sub(n.at) <= KEEP_AGE);
        self.kept.sort_by_key(|n| std::cmp::Reverse(n.at));
        self.kept.truncate(KEEP_LIMIT);

        let mut all = live.clone();
        all.extend_from_slice(&self.kept);
        all.sort_by_key(|n| std::cmp::Reverse((n.at, n.id)));
        self.live = Some(live);
        (all, new)
    }
}

pub fn start(post: Post<Event>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let _ = tx.send(Cmd::Look);
    crate::util::thread("notifications", move || {
        let Ok(l) = UserNotificationListener::Current() else { return post(Event::Denied) };
        let allowed = |s: Result<UserNotificationListenerAccessStatus>| s.is_ok_and(|s| s == UserNotificationListenerAccessStatus::Allowed);
        let mut denied = !allowed(l.GetAccessStatus()) && !allowed(l.RequestAccessAsync().and_then(|a| a.join()));
        if denied {
            post(Event::Denied);
        }
        let mut last: Vec<Note> = vec![];
        // Since when it cannot be read, and when to ask Windows instead.
        let (mut late, mut asks): (Option<Instant>, _) = (None, Asks::default());
        let mut inbox = Inbox::default();
        let mut looks = Looks::default();
        loop {
            // The change event only works for packaged apps, so see whether something was written. Now and then look
            // anyway: some run out.
            match rx.recv_timeout(TURN) {
                Ok(Cmd::Remove(id)) => {
                    if inbox.remove(id) {
                        let _ = l.RemoveNotification(id);
                    }
                    looks.again();
                }
                Ok(Cmd::Clear) => {
                    // `ClearNotifications` finds nothing unless the program was installed as a package.
                    for id in inbox.clear() {
                        let _ = l.RemoveNotification(id);
                    }
                    looks.again();
                }
                Ok(Cmd::Look) => looks.again(),
                Err(RecvTimeoutError::Timeout) => {}
                Ok(Cmd::Stop) | Err(_) => break,
            }
            if !inbox.kept.is_empty() && inbox.has_expired(crate::util::now()) {
                looks.again();
            }
            // Before the look: what is written during it counts for the next one.
            if !looks.due(stamp()) {
                continue;
            }
            let access = l.GetAccessStatus();
            if !allowed(access.clone()) {
                // It can be taken back at any time. No answer is not a no.
                if access.is_ok() && !std::mem::replace(&mut denied, true) {
                    post(Event::Denied);
                }
                looks.again();
                continue;
            }
            let (ids, live): (Vec<u32>, Vec<Note>) = match read(&last) {
                Some(v) => {
                    late = None;
                    (v.iter().map(|n| n.id).collect(), v)
                }
                // Windows may be busy with it.
                None if late.get_or_insert_with(Instant::now).elapsed() < 5 * TURN => {
                    looks.again();
                    continue;
                }
                None => {
                    let mark = stamp();
                    if asks.due(mark, Instant::now()) {
                        let list = l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join());
                        asks.asked(Instant::now(), list.is_ok());
                        // To see how it was left.
                        looks.again();
                        let Ok(list) = list else { continue };
                        ((&list).into_iter().filter_map(|n| n.Id().ok()).collect(), list.into_iter().filter_map(|n| ask(&n).ok()).collect())
                    } else if let Some(cached) = inbox.cached() {
                        if !asks.knows(&mark) {
                            looks.again();
                        }
                        // Still the same, except for what the user got rid of.
                        cached
                    } else {
                        looks.again();
                        continue;
                    }
                }
            };
            let (all, new) = inbox.update(&ids, live, crate::util::now());
            // Even if there is nothing, now that it may be read.
            if std::mem::take(&mut denied) || all != last || !new.is_empty() {
                last = all.clone();
                post(Event::All(all, new));
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Notifications::*;

    /// Stands for a program that listens to clicks.
    #[implement(INotificationActivationCallback)]
    struct Ear(std::sync::mpsc::Sender<(String, String)>);
    impl INotificationActivationCallback_Impl for Ear_Impl {
        fn Activate(&self, app: &PCWSTR, words: &PCWSTR, _: *const NOTIFICATION_USER_INPUT_DATA, _: u32) -> Result<()> {
            let _ = unsafe { self.0.send((app.to_string()?, words.to_string()?)) };
            Ok(())
        }
    }
    #[implement(IClassFactory)]
    struct Door(INotificationActivationCallback);
    impl IClassFactory_Impl for Door_Impl {
        fn CreateInstance(&self, _: Ref<IUnknown>, iid: *const GUID, out: *mut *mut std::ffi::c_void) -> Result<()> {
            unsafe { self.0.query(iid, out).ok() }
        }
        fn LockServer(&self, _: BOOL) -> Result<()> {
            Ok(())
        }
    }
    #[test]
    fn the_program_hears_of_a_click() {
        let class = GUID::from_u128(0x3f0c1a52_7d6e_4b1c_9a57_52c1d90e6b11 ^ std::process::id() as u128);
        let (tx, rx) = channel();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            assert!(tell(&class, "Some.App", "a").is_err(), "nobody listens yet");
            let door: IClassFactory = Door(Ear(tx).into()).into();
            let open = CoRegisterClassObject(&class, &door, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE).unwrap();
            tell(&class, "Some.App", "action=open&chat=7").unwrap();
            CoRevokeClassObject(open).unwrap();
        }
        assert_eq!(rx.try_recv().unwrap(), ("Some.App".to_string(), "action=open&chat=7".to_string()));
    }
    #[test]
    fn only_current_toasts_are_read() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        assert!(notes(&db, 0, 0, &[]).is_none(), "a list that looks different is not an empty one");
        for sql in [
            c"CREATE TEMP TABLE NotificationHandler (RecordId, PrimaryId)",
            c"CREATE TEMP TABLE Notification (Id, HandlerId, Type, Payload, ExpiryTime, ArrivalTime, ExpiresOnReboot, BootId, \"Group\", Tag)",
            c"INSERT INTO NotificationHandler VALUES (1, 'Some.App')",
            c"INSERT INTO Notification SELECT column1, 1, column2, '<toast><visual><binding><text>Hi</text><text>there</text></binding></visual></toast>', (column3 + 11644473600) * 10000000, (900 + 11644473600) * 10000000, column4, column5 * 10000000, NULL, NULL
              FROM (VALUES (1, 'toast', 1001, 0, 100), (2, 'toast', 1000, 0, 500), (3, 'toast', -11644473600, 1, 500), (4, 'toast', NULL, 'TRUE', 0), (5, 'badge', 1001, 0, 500),
                            (6, 'toast', NULL, 1, 100), (7, 'toast', NULL, 'TRUE', 100), (8, 'toast', NULL, 1, 450))",
        ] {
            db.rows(sql, 0).unwrap();
        }
        let known = Note { id: 9, app: "Some app".into(), aumid: "Some.App".into(), title: String::new(), body: String::new(), at: 0, face: None, click: None, source: None, tray: None, asks: false };
        let all = notes(&db, 1000, 500 * SECOND, std::slice::from_ref(&known)).unwrap();
        assert_eq!(all.iter().map(|n| n.id).collect::<Vec<_>>(), [1, 3, 4, 8], "2 has run out, 5 is no toast, 6 and 7 are from before the restart");
        assert_eq!(all[0], Note { id: 1, title: "Hi".into(), body: "there".into(), at: 900, ..known });
        for sql in [
            c"CREATE TEMP TABLE NotificationData (NotificationId, Key, Value)",
            c"INSERT INTO NotificationData VALUES (1, 'who', 'Jan'), (3, 'who', 'Ola')",
            c"UPDATE Notification SET Payload = replace(Payload, 'Hi', '{who}')",
        ] {
            db.rows(sql, 0).unwrap();
        }
        let all = notes(&db, 1000, 500 * SECOND, &[]).unwrap();
        assert_eq!(all.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["Jan", "Ola", "{who}", "{who}"]);
    }

    fn note(id: u32, sender: &str, title: &str, at: i64) -> Note {
        Note { id, app: sender.into(), aumid: sender.into(), title: title.into(), body: String::new(), at, face: None, click: None, source: None, tray: None, asks: false }
    }
    fn look(inbox: &mut Inbox, live: Vec<Note>, now: i64) -> (Vec<u32>, Vec<u32>) {
        let present: Vec<u32> = live.iter().map(|n| n.id).collect();
        let (all, new) = inbox.update(&present, live, now);
        (all.into_iter().map(|n| n.id).collect(), new)
    }
    fn ids(all: &[u32], new: &[u32]) -> (Vec<u32>, Vec<u32>) {
        (all.to_vec(), new.to_vec())
    }

    #[test]
    fn withdrawn_after_ten_seconds_is_kept_and_not_announced_again() {
        let mut inbox = Inbox::default();
        assert_eq!(look(&mut inbox, vec![], 1000), ids(&[], &[]));
        assert_eq!(look(&mut inbox, vec![note(1, "brave", "hi", 1000)], 1000), ids(&[1], &[1]));
        assert_eq!(look(&mut inbox, vec![], 1010), ids(&[1], &[]));
        // Unrelated notifications coming and going do not re-announce the kept one.
        assert_eq!(look(&mut inbox, vec![note(2, "mail", "news", 1020)], 1020), ids(&[2, 1], &[2]));
        assert_eq!(look(&mut inbox, vec![], 1320), ids(&[1], &[]));
    }

    #[test]
    fn disappeared_after_five_minutes_is_not_kept() {
        let mut inbox = Inbox::default();
        assert_eq!(look(&mut inbox, vec![], 1000), ids(&[], &[]));
        assert_eq!(look(&mut inbox, vec![note(1, "mail", "hi", 1000)], 1000), ids(&[1], &[1]));
        assert_eq!(look(&mut inbox, vec![note(1, "mail", "hi", 1000)], 1020), ids(&[1], &[]));
        assert_eq!(look(&mut inbox, vec![], 1300), ids(&[], &[]));
        // Right on the 30 s boundary is kept; 31 s is not.
        assert_eq!(look(&mut inbox, vec![note(2, "brave", "edge", 2000)], 2000), ids(&[2], &[2]));
        assert_eq!(look(&mut inbox, vec![], 2030), ids(&[2], &[]));
        assert_eq!(look(&mut inbox, vec![note(3, "brave", "late", 3000)], 3000), ids(&[3, 2], &[3]));
        assert_eq!(look(&mut inbox, vec![], 3031), ids(&[2], &[]));
    }

    #[test]
    fn replaced_by_same_sender_in_same_look_is_not_kept() {
        let mut inbox = Inbox::default();
        assert_eq!(look(&mut inbox, vec![], 1000), ids(&[], &[]));
        assert_eq!(look(&mut inbox, vec![note(1, "dl", "10%", 1000)], 1000), ids(&[1], &[1]));
        assert_eq!(look(&mut inbox, vec![note(2, "dl", "20%", 1002)], 1002), ids(&[2], &[2]));
        // Same-second updates also replace instead of piling up.
        assert_eq!(look(&mut inbox, vec![note(3, "dl", "30%", 1002)], 1002), ids(&[3], &[3]));
        // A different sender in the same look does not replace it.
        assert_eq!(look(&mut inbox, vec![note(4, "mail", "hi", 1005)], 1005), ids(&[4, 3], &[4]));
        // Two overlapping notifications from the same sender: the second was already live, so withdrawing the first keeps it.
        assert_eq!(look(&mut inbox, vec![note(5, "brave", "a", 2000)], 2000), ids(&[5, 3], &[5]));
        assert_eq!(look(&mut inbox, vec![note(5, "brave", "a", 2000), note(6, "brave", "b", 2005)], 2005), ids(&[6, 5, 3], &[6]));
        assert_eq!(look(&mut inbox, vec![note(6, "brave", "b", 2005)], 2010), ids(&[6, 5, 3], &[]));
    }

    #[test]
    fn different_websites_in_same_browser_do_not_replace_each_other() {
        let site = |id, src: &str, title: &str, at| Note { source: Some(src.into()), ..note(id, "brave", title, at) };
        let mut inbox = Inbox::default();
        assert_eq!(look(&mut inbox, vec![], 1000), ids(&[], &[]));
        assert_eq!(look(&mut inbox, vec![site(1, "facebook.com", "msg", 1000)], 1000), ids(&[1], &[1]));
        // Another website from the same browser in the same look does not replace it.
        assert_eq!(look(&mut inbox, vec![site(2, "instagram.com", "like", 1010)], 1010), ids(&[2, 1], &[2]));
        // A newer notification from the same website in the same look does replace it.
        assert_eq!(look(&mut inbox, vec![site(3, "instagram.com", "two likes", 1015)], 1015), ids(&[3, 1], &[3]));
    }

    #[test]
    fn removed_notification_stays_gone_whether_live_or_kept() {
        let mut inbox = Inbox::default();
        assert_eq!(look(&mut inbox, vec![], 1000), ids(&[], &[]));
        assert_eq!(look(&mut inbox, vec![note(7, "a", "x", 1000), note(8, "b", "y", 1001)], 1001), ids(&[8, 7], &[8, 7]));
        // The user dismissed 7 while Windows still lists it.
        assert!(inbox.remove(7));
        assert_eq!(look(&mut inbox, vec![note(7, "a", "x", 1000), note(8, "b", "y", 1001)], 1002), ids(&[8], &[]));
        // Once Windows drops 7, it is not kept and its id is forgotten.
        assert_eq!(look(&mut inbox, vec![note(8, "b", "y", 1001)], 1005), ids(&[8], &[]));
        assert!(inbox.gone.is_empty());
        // Removed and dropped by Windows immediately within 30 s: still not kept.
        assert_eq!(look(&mut inbox, vec![note(8, "b", "y", 1001), note(9, "a", "z", 1010)], 1010), ids(&[9, 8], &[9]));
        assert!(inbox.remove(9));
        assert_eq!(look(&mut inbox, vec![note(8, "b", "y", 1001)], 1011), ids(&[8], &[]));
        assert!(inbox.gone.is_empty());
        // A kept notification is removed at once even when Windows no longer lists it.
        assert_eq!(look(&mut inbox, vec![], 1015), ids(&[8], &[]));
        assert!(!inbox.remove(8));
        assert_eq!(look(&mut inbox, vec![], 1020), ids(&[], &[]));
        assert!(inbox.gone.is_empty());
    }

    #[test]
    fn cleared_notifications_stay_gone_whether_live_or_kept() {
        let mut inbox = Inbox::default();
        assert_eq!(look(&mut inbox, vec![], 1000), ids(&[], &[]));
        assert_eq!(look(&mut inbox, vec![note(1, "brave", "a", 1000)], 1000), ids(&[1], &[1]));
        // 1 is withdrawn and kept.
        assert_eq!(look(&mut inbox, vec![], 1010), ids(&[1], &[]));
        assert_eq!(look(&mut inbox, vec![note(2, "a", "b", 1014), note(3, "a", "c", 1015)], 1015), ids(&[3, 2, 1], &[3, 2]));
        // Clear drops kept 1 at once, returns only the live ids for Windows, and holds them back while Windows still lists them.
        assert_eq!(inbox.clear(), [3, 2]);
        assert_eq!(look(&mut inbox, vec![note(3, "a", "c", 1015), note(2, "a", "b", 1014)], 1016), ids(&[], &[]));
        // Windows drops 2 within 30 s: not kept, and forgotten.
        assert_eq!(look(&mut inbox, vec![note(3, "a", "c", 1015)], 1018), ids(&[], &[]));
        // A genuinely new notification is not held back.
        assert_eq!(look(&mut inbox, vec![note(3, "a", "c", 1015), note(4, "b", "d", 1020)], 1020), ids(&[4], &[4]));
        assert_eq!(look(&mut inbox, vec![], 1400), ids(&[], &[]));
        assert!(inbox.gone.is_empty());
        // Clear when Windows drops everything immediately within 30 s: nothing is kept.
        assert_eq!(look(&mut inbox, vec![note(5, "brave", "e", 2000)], 2000), ids(&[5], &[5]));
        assert_eq!(inbox.clear(), [5]);
        // A notification arriving right after clear is not swallowed.
        assert_eq!(look(&mut inbox, vec![note(6, "mail", "new", 2001)], 2001), ids(&[6], &[6]));
        // Once dropped, an earlier id may be reused.
        assert_eq!(look(&mut inbox, vec![note(2, "a", "again", 2010)], 2010), ids(&[2, 6], &[2]));
    }

    #[test]
    fn kept_caps_at_fifty_dropping_oldest() {
        let mut inbox = Inbox::default();
        look(&mut inbox, vec![], 0);
        for i in 1..=55u32 {
            let t = i as i64 * 100;
            look(&mut inbox, vec![note(i, "brave", "hi", t)], t);
            look(&mut inbox, vec![], t + 10);
        }
        let (all, new) = look(&mut inbox, vec![], 6000);
        assert!(new.is_empty());
        let expected: Vec<u32> = (6..=55).rev().collect();
        assert_eq!(all.len(), KEEP_LIMIT);
        assert_eq!(all, expected);
    }

    #[test]
    fn kept_expires_after_three_days() {
        let mut inbox = Inbox::default();
        look(&mut inbox, vec![], 1000);
        look(&mut inbox, vec![note(1, "brave", "hi", 1000)], 1000);
        assert_eq!(look(&mut inbox, vec![], 1010), ids(&[1], &[]));
        let edge = 1000 + KEEP_AGE;
        assert!(!inbox.has_expired(edge));
        assert_eq!(look(&mut inbox, vec![], edge), ids(&[1], &[]));
        assert!(inbox.has_expired(edge + 1));
        assert_eq!(look(&mut inbox, vec![], edge + 1), ids(&[], &[]));
    }

    #[test]
    fn reused_id_counts_as_new_and_replaces_kept() {
        let mut inbox = Inbox::default();
        assert_eq!(look(&mut inbox, vec![], 1000), ids(&[], &[]));
        assert_eq!(look(&mut inbox, vec![note(1, "brave", "old", 1000)], 1000), ids(&[1], &[1]));
        assert_eq!(look(&mut inbox, vec![], 1010), ids(&[1], &[]));
        let (all, new) = inbox.update(&[1], vec![note(1, "mail", "fresh", 1200)], 1200);
        assert_eq!(new, [1]);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].title, "fresh");
        assert_eq!(look(&mut inbox, vec![note(1, "mail", "fresh", 1200)], 1205), ids(&[1], &[]));
    }

    #[test]
    fn kept_note_keeps_click_and_source_and_breaks_ties_by_id() {
        let mut inbox = Inbox::default();
        look(&mut inbox, vec![], 1000);
        let first = Note { click: Some(Click::Tell("chat=7".into())), source: Some("facebook.com".into()), ..note(1, "brave", "a", 1000) };
        let second = Note { click: Some(Click::Open("https://example.com".into())), ..note(2, "mail", "b", 1000) };
        inbox.update(&[1, 2], vec![first.clone(), second.clone()], 1000);
        let (all, new) = inbox.update(&[], vec![], 1010);
        assert!(new.is_empty());
        assert_eq!(all, [second, first]);
    }

    #[test]
    fn cached_fallback_keeps_live_and_kept_apart() {
        let mut inbox = Inbox::default();
        assert!(inbox.cached().is_none());
        look(&mut inbox, vec![], 1000);
        look(&mut inbox, vec![note(1, "brave", "a", 1000)], 1000);
        // 1 is withdrawn and kept; 2 stays live.
        assert_eq!(look(&mut inbox, vec![note(2, "mail", "b", 1010)], 1010), ids(&[2, 1], &[2]));
        // While Windows is not asked again, cached() only reports live 2 as present.
        let (present, live) = inbox.cached().unwrap();
        assert_eq!(present, [2]);
        assert_eq!(inbox.update(&present, live, 1020).0.iter().map(|n| n.id).collect::<Vec<_>>(), [2, 1]);
        // Dismissing live 2 during fallback holds it in gone across ticks, while kept 1 stays.
        assert!(inbox.remove(2));
        let (present, live) = inbox.cached().unwrap();
        let (all, new) = inbox.update(&present, live, 1021);
        assert_eq!((all.iter().map(|n| n.id).collect::<Vec<_>>(), new), (vec![1], vec![]));
        assert!(inbox.gone.contains(&2));
        let (present, live) = inbox.cached().unwrap();
        let (all, _) = inbox.update(&present, live, 1022);
        assert_eq!(all.iter().map(|n| n.id).collect::<Vec<_>>(), [1]);
        assert!(inbox.gone.contains(&2));
        // Dismissing kept 1 during fallback drops it at once.
        assert!(!inbox.remove(1));
        let (present, live) = inbox.cached().unwrap();
        let (all, _) = inbox.update(&present, live, 1023);
        assert!(all.is_empty());
        // Once Windows is asked again and still lists 2, 2 stays hidden; once Windows drops 2, gone clears.
        assert_eq!(look(&mut inbox, vec![note(2, "mail", "b", 1010)], 1060), ids(&[], &[]));
        assert_eq!(look(&mut inbox, vec![], 1070), ids(&[], &[]));
        assert!(inbox.gone.is_empty());
    }
}
