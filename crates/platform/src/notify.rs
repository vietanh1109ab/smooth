//! Notifications that other apps show.
use crate::sqlite::Db;
use crate::Post;
use smooth_core::looks::Looks;
use smooth_core::toast::{face, lines, link, Face};
use std::collections::HashSet;
use std::ffi::CStr;
use std::fs::File;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};
use windows::core::*;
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
    /// Where a click leads, when the notification says so itself.
    pub link: Option<String>,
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
}

/// The list that Windows itself keeps.
fn database() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\Windows\Notifications\wpndatabase.db"))
}
type Stamp = (u64, SystemTime);
/// Changes whenever a notification comes or goes, and costs next to nothing to ask for. The time in the
/// folder lags behind, only an open file tells the real one.
fn stamp() -> Option<(Stamp, Option<Stamp>)> {
    let of = |p: PathBuf| {
        let m = File::open(p).ok()?.metadata().ok()?;
        Some((m.len(), m.modified().ok()?))
    };
    let db = database()?;
    // New entries go to a second file first, which is not always there.
    Some((of(db.clone())?, of(db.with_extension("db-wal"))))
}

/// Read them from the list that Windows itself keeps. The official way to the words of a notification brings
/// some builds of Windows 11 down, along with whoever asked, as soon as there are three of them. It also leaves
/// out the pictures. `None` when the list cannot be read or looks different than expected. `known` are those
/// from the last time.
fn read(ids: &[u32], known: &[Note]) -> Option<Vec<Note>> {
    if ids.is_empty() {
        return Some(vec![]);
    }
    const ONE: &CStr = c"SELECT n.Payload, h.PrimaryId, n.ArrivalTime FROM Notification n JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Id = ?1 ORDER BY n.ArrivalTime DESC LIMIT 1";
    let db = Db::open(&database()?)?;
    let mut out = vec![];
    for id in ids {
        let Some([xml, sender, at]) = db.rows(ONE, *id as i64)?.pop().and_then(|r| <[String; 3]>::try_from(r).ok()) else { continue };
        let mut lines = lines(&xml);
        let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
        out.push(Note {
            id: *id,
            app: known.iter().find(|n| n.aumid == sender).map_or_else(|| crate::apps::sender_name(&sender), |n| n.app.clone()),
            aumid: sender,
            title,
            body: lines.join("\n"),
            at: at.parse::<i64>().unwrap_or(0) / 10_000_000 - 11_644_473_600,
            face: face(&xml),
            link: link(&xml),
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
        at: n.CreationTime()?.UniversalTime / 10_000_000 - 11_644_473_600,
        face: None,
        link: None,
    })
}

/// How soon after arrival a disappeared notification counts as withdrawn rather than read.
const WITHDRAWN_WITHIN: i64 = 30;
/// Kept notifications older than this are dropped.
const KEEP_AGE: i64 = 3 * 86_400;
/// Maximum number of withdrawn notifications kept in memory, oldest dropped first.
const KEEP_LIMIT: usize = 50;

fn same_sender(a: &Note, b: &Note) -> bool {
    if !a.aumid.is_empty() || !b.aumid.is_empty() {
        a.aumid == b.aumid
    } else {
        !a.app.is_empty() && a.app == b.app
    }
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
    /// The user cleared everything; applies on the next look.
    cleared: bool,
}

impl Inbox {
    fn ready(&self) -> bool {
        self.live.is_some()
    }
    fn has_expired(&self, now: i64) -> bool {
        self.kept.iter().any(|n| now.saturating_sub(n.at) > KEEP_AGE)
    }
    fn remove(&mut self, id: u32) {
        self.kept.retain(|n| n.id != id);
        self.gone.insert(id);
    }
    fn clear(&mut self) {
        self.kept.clear();
        self.cleared = true;
    }
    /// Reconcile a look at Windows (`present`: all ids it listed, `live`: readable notes) at UTC `now`.
    /// Returns the combined list (newest first) and the ids of newly arrived notifications.
    fn update(&mut self, present: &[u32], mut live: Vec<Note>, now: i64) -> (Vec<Note>, Vec<u32>) {
        let cleared = std::mem::take(&mut self.cleared);
        if cleared {
            self.gone.extend(present.iter().copied());
        }
        live.retain(|n| !n.title.is_empty() || !n.body.is_empty());
        // Leave out the ones the user got rid of, so a closed panel stays cleared.
        live.retain(|n| !self.gone.contains(&n.id));
        live.sort_by_key(|n| std::cmp::Reverse(n.at));

        let live_ids: HashSet<u32> = live.iter().map(|n| n.id).collect();
        // What was there before we started is not news; kept ones are never announced again.
        let new: Vec<u32> = match &self.live {
            None => vec![],
            Some(prev) => live.iter().filter(|n| !prev.iter().any(|p| p.id == n.id)).map(|n| n.id).collect(),
        };

        let mut fresh_kept = vec![];
        if let Some(prev) = self.live.take().filter(|_| !cleared) {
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
        all.sort_by_key(|n| std::cmp::Reverse(n.at));
        self.live = Some(live);
        (all, new)
    }
}

pub fn start(post: Post<Event>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("notifications", move || {
        let Ok(l) = UserNotificationListener::Current() else { return post(Event::Denied) };
        let allowed = |s: Result<UserNotificationListenerAccessStatus>| s.is_ok_and(|s| s == UserNotificationListenerAccessStatus::Allowed);
        if !allowed(l.GetAccessStatus()) && !allowed(l.RequestAccessAsync().and_then(|a| a.join())) {
            post(Event::Denied);
        }
        let mut last: Vec<Note> = vec![];
        // What there was at the last look, words or not.
        let (mut looked, mut late): (Vec<u32>, u32) = (vec![], 0);
        let mut inbox = Inbox::default();
        // Still to be done, if the look right after it fails.
        let mut forced = false;
        let mut looks = Looks::default();
        loop {
            // The change event only works for packaged apps, so look every now and then. Every notification
            // there is costs several calls into another process, so ask first whether anything was written.
            match rx.recv_timeout(Duration::from_millis(1500)) {
                Ok(Cmd::Remove(id)) => {
                    let _ = l.RemoveNotification(id);
                    inbox.remove(id);
                    forced = true;
                    looks.again();
                }
                Ok(Cmd::Clear) => {
                    let _ = l.ClearNotifications();
                    inbox.clear();
                    forced = true;
                    looks.again();
                }
                Ok(Cmd::Look) => looks.again(),
                Err(RecvTimeoutError::Timeout) => {}
                Err(_) => break,
            }
            // Before the look: what is written during it counts for the next one.
            if !looks.due(stamp()) {
                continue;
            }
            if !allowed(l.GetAccessStatus()) {
                looks.again();
                continue;
            }
            let Ok(list) = l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join()) else {
                looks.again();
                continue;
            };
            let ids: Vec<u32> = (&list).into_iter().filter_map(|n| n.Id().ok()).collect();
            let now = crate::util::now();
            if !forced && inbox.ready() && !inbox.has_expired(now) && ids.len() == looked.len() && ids.iter().all(|i| looked.contains(i)) {
                continue;
            }
            let live = match read(&ids, &last) {
                Some(v) => v,
                None if late < 5 => {
                    late += 1;
                    looks.again();
                    continue;
                }
                None => list.into_iter().filter_map(|n| ask(&n).ok()).collect(),
            };
            // One that is not written down yet is there the next time. If it never is, that is that.
            late = if live.len() < ids.len() && late < 5 { late + 1 } else { 0 };
            forced = false;
            let (all, new) = inbox.update(&ids, live, now);
            looked = if late == 0 {
                ids
            } else {
                looks.again();
                vec![]
            };
            if all != last || !new.is_empty() {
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

    fn note(id: u32, sender: &str, title: &str, at: i64) -> Note {
        Note { id, app: sender.into(), aumid: sender.into(), title: title.into(), body: String::new(), at, face: None, link: None }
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
    fn removed_notification_stays_gone_whether_live_or_kept() {
        let mut inbox = Inbox::default();
        assert_eq!(look(&mut inbox, vec![], 1000), ids(&[], &[]));
        assert_eq!(look(&mut inbox, vec![note(7, "a", "x", 1000), note(8, "b", "y", 1001)], 1001), ids(&[8, 7], &[8, 7]));
        // The user dismissed 7 while Windows still lists it.
        inbox.remove(7);
        assert_eq!(look(&mut inbox, vec![note(7, "a", "x", 1000), note(8, "b", "y", 1001)], 1002), ids(&[8], &[]));
        // Once Windows drops 7, it is not kept and its id is forgotten.
        assert_eq!(look(&mut inbox, vec![note(8, "b", "y", 1001)], 1005), ids(&[8], &[]));
        assert!(inbox.gone.is_empty());
        // Removed and dropped by Windows immediately within 30 s: still not kept.
        assert_eq!(look(&mut inbox, vec![note(8, "b", "y", 1001), note(9, "a", "z", 1010)], 1010), ids(&[9, 8], &[9]));
        inbox.remove(9);
        assert_eq!(look(&mut inbox, vec![note(8, "b", "y", 1001)], 1011), ids(&[8], &[]));
        assert!(inbox.gone.is_empty());
        // A kept notification is removed at once even when Windows no longer lists it.
        assert_eq!(look(&mut inbox, vec![], 1015), ids(&[8], &[]));
        inbox.remove(8);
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
        // Clear removes kept 1 at once and holds back 2 and 3 while Windows still lists them.
        inbox.clear();
        assert_eq!(look(&mut inbox, vec![note(3, "a", "c", 1015), note(2, "a", "b", 1014)], 1016), ids(&[], &[]));
        // Windows drops 2 within 30 s: not kept, and forgotten.
        assert_eq!(look(&mut inbox, vec![note(3, "a", "c", 1015)], 1018), ids(&[], &[]));
        // A genuinely new notification is not held back.
        assert_eq!(look(&mut inbox, vec![note(3, "a", "c", 1015), note(4, "b", "d", 1020)], 1020), ids(&[4], &[4]));
        assert_eq!(look(&mut inbox, vec![], 1400), ids(&[], &[]));
        assert!(inbox.gone.is_empty());
        // Clear when Windows drops everything immediately within 30 s: nothing is kept.
        assert_eq!(look(&mut inbox, vec![note(5, "brave", "e", 2000)], 2000), ids(&[5], &[5]));
        inbox.clear();
        assert_eq!(look(&mut inbox, vec![], 2001), ids(&[], &[]));
        // Once dropped, an earlier id may be reused.
        assert_eq!(look(&mut inbox, vec![note(2, "a", "again", 2010)], 2010), ids(&[2], &[2]));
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
}
