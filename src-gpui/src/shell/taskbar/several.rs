//! The taskbar monitor on several displays' taskbars at once
//! (`TaskbarMonitor::spread`): one `Monitor` each, on a thread of its own,
//! with the same settings and readings (`Monitors`). The leading one always
//! sits on a taskbar, the primary display's while the display chosen is
//! away; the others show only on their own displays' taskbars.
//!
//! Each tells the interface about itself apart (`Told`). The interface asks
//! about one monitor, as when there is one: the monitor being moved, else
//! the one the pointer last used, else one that shows (`front`), so that a
//! panel or a card opens over the taskbar it was asked for on.

use super::{
    Action, Adjust, Adjusted, Glow, Group, Hovered, Look, Monitor, Spot, State, Target, rounded,
};
use crate::settings::{TaskbarMonitor, TaskbarOffsets, TaskbarPlace, ValueFormat};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;

/// The leading monitor's slot; the others take the numbers after it.
pub(super) const LEAD: u32 = 0;

/// What a monitor tells the interface about itself.
#[derive(Default)]
pub(super) struct Told {
    /// Its window on screen, physical pixels (left, top, right, bottom);
    /// none while it is not shown.
    pub shown: Option<[i32; 4]>,
    /// While it shows: the display chosen for it (empty for the primary
    /// one) and whether the primary display's taskbar stands in for that
    /// display's.
    pub on: Option<(String, bool)>,
    /// The readings it has no room for, by their keys (`Cell::key`), while
    /// it is on a taskbar: all of them when none fits.
    pub cut: Vec<String>,
    /// What the pointer last rested on, while it stays on the monitor.
    pub hovered: Option<Hovered>,
    /// Where the readings shown and the mark lie in its window
    /// (`Layout::spots`), while it shows.
    pub spots: Vec<Spot>,
    /// What lit up under the pointer as it was last drawn.
    pub lit: Option<Glow>,
    /// Where it lies while it is being moved along its taskbar.
    pub adjusted: Option<Adjusted>,
}

/// What each monitor told, by its slot.
static TOLD: Mutex<BTreeMap<u32, Told>> = Mutex::new(BTreeMap::new());
/// The monitor the pointer last pressed, or rested on.
static POINTED: AtomicU32 = AtomicU32::new(LEAD);
/// The monitor whose panel was last asked for: its "adjust" moves it.
static PANEL: AtomicU32 = AtomicU32::new(LEAD);

/// Changes what the monitor `slot` tells.
pub(super) fn tell<R>(slot: u32, change: impl FnOnce(&mut Told) -> R) -> R {
    change(TOLD.lock().unwrap().entry(slot).or_default())
}

/// The monitor `slot` is gone.
pub(super) fn forget(slot: u32) {
    TOLD.lock().unwrap().remove(&slot);
}

/// The monitor `slot` asks `action` of the interface: with the pointer's,
/// it is the one the interface then asks about.
pub(super) fn pointed(slot: u32, action: Action) {
    match action {
        Action::Toggle | Action::Press | Action::Rest => POINTED.store(slot, Ordering::Relaxed),
        Action::Context => {
            POINTED.store(slot, Ordering::Relaxed);
            PANEL.store(slot, Ordering::Relaxed);
        }
        _ => {}
    }
}

/// Whether a monitor shows readings, so that sampling keeps the shown
/// window's pace.
pub(super) fn live() -> bool {
    TOLD.lock()
        .unwrap()
        .values()
        .any(|told| told.shown.is_some())
}

/// Reads what the monitor the interface asks about told; none without one.
pub(super) fn front<R>(read: impl FnOnce(&Told) -> R) -> Option<R> {
    let told = TOLD.lock().unwrap();
    front_of(&told, POINTED.load(Ordering::Relaxed)).map(read)
}

/// The monitor being moved, else `pointed` while it shows, else the first
/// that shows, else the first with readings it has no room for, else the
/// first.
fn front_of(told: &BTreeMap<u32, Told>, pointed: u32) -> Option<&Told> {
    told.values()
        .find(|told| told.adjusted.is_some())
        .or_else(|| told.get(&pointed).filter(|told| told.shown.is_some()))
        .or_else(|| told.values().find(|told| told.shown.is_some()))
        .or_else(|| told.values().find(|told| !told.cut.is_empty()))
        .or_else(|| told.values().next())
}

/// The slot of the monitor that takes what the interface asks of the one
/// being moved: the one being moved, else the one whose panel was opened.
fn adjusting() -> u32 {
    let told = TOLD.lock().unwrap();
    told.iter()
        .find(|(_, told)| told.adjusted.is_some())
        .map_or_else(|| PANEL.load(Ordering::Relaxed), |(slot, _)| *slot)
}

/// The monitors running: dropping them does not stop them, `close` does.
pub(crate) struct Monitors {
    /// The main window, `HWND` as a number.
    main: isize,
    lead: Monitor,
    /// The other displays' monitors, by the display's key and the slot.
    more: Vec<(String, u32, Monitor)>,
    /// The next slot: none is used twice, so that a monitor on its way out
    /// never speaks for one that came after it.
    next: u32,
    test: bool,
}

/// What the settings say of every monitor alike.
struct Settings {
    place: TaskbarPlace,
    offsets: TaskbarOffsets,
    look: Look,
    font: String,
}

impl Settings {
    fn of(monitor: &TaskbarMonitor) -> Self {
        Self {
            place: monitor.place,
            offsets: monitor.offsets,
            look: Look::from(monitor),
            font: monitor.font.clone(),
        }
    }

    /// A monitor's first state on `display`'s taskbar.
    fn state(self, display: String, groups: Arc<Vec<Group>>, format: ValueFormat) -> State {
        State {
            place: self.place,
            offsets: self.offsets,
            look: self.look,
            display,
            font: self.font,
            groups,
            format,
            revision: 1,
            closed: false,
            seek: false,
        }
    }
}

/// The taskbars `monitor` belongs on now: the leading monitor's display,
/// and the others'. A test's stand-ins belong to one monitor's thread, so
/// that a test instance has the leading one alone.
fn spread(monitor: &TaskbarMonitor, test: bool) -> (String, Vec<String>) {
    let displays = super::super::displays::displays()
        .into_iter()
        .map(|display| (display.key, display.primary))
        .collect::<Vec<_>>();
    let spread = monitor.spread(&displays);
    let more = if test { Vec::new() } else { spread.more };
    (spread.lead, more)
}

impl Monitors {
    /// Starts the monitors; clicks on them are posted to `main`.
    pub fn spawn(main: HWND, monitor: &TaskbarMonitor, test: bool) -> std::io::Result<Self> {
        let (display, more) = spread(monitor, test);
        let state = Settings::of(monitor).state(display, Arc::default(), ValueFormat::default());
        let mut monitors = Self {
            main: main.0 as isize,
            lead: Monitor::spawn(main, LEAD, state, test)?,
            more: Vec::new(),
            next: LEAD + 1,
            test,
        };
        monitors.add(monitor, more);
        Ok(monitors)
    }

    /// Puts the monitors where `monitor` says on the displays there are
    /// now, as it says they look.
    pub fn apply(&mut self, monitor: &TaskbarMonitor) {
        let (display, more) = spread(monitor, self.test);
        // Those no longer wanted go first: the leading one may take over a
        // taskbar one of them sits on.
        let mut going = Vec::new();
        for entry in std::mem::take(&mut self.more) {
            if more.contains(&entry.0) {
                self.more.push(entry);
            } else {
                entry.2.leave();
                going.push(entry.2);
            }
        }
        let until = Instant::now() + Duration::from_millis(200);
        for monitor in going {
            monitor.gone(until.saturating_duration_since(Instant::now()));
        }
        let place = |running: &Monitor, display: String| {
            let settings = Settings::of(monitor);
            running.place(
                settings.place,
                settings.offsets,
                settings.look,
                display,
                settings.font,
            );
        };
        place(&self.lead, display);
        for (display, _, running) in &self.more {
            place(running, display.clone());
        }
        self.add(monitor, more);
    }

    /// Starts the monitors of `displays` that do not run yet, with the
    /// leading one's readings.
    fn add(&mut self, monitor: &TaskbarMonitor, displays: Vec<String>) {
        for display in displays {
            if self.more.iter().any(|(running, ..)| *running == display) {
                continue;
            }
            let (groups, format) = {
                let state = self.lead.shared.state.lock().unwrap();
                (state.groups.clone(), state.format)
            };
            let state = Settings::of(monitor).state(display.clone(), groups, format);
            let slot = self.next;
            self.next += 1;
            match Monitor::spawn(HWND(self.main as _), slot, state, self.test) {
                Ok(started) => self.more.push((display, slot, started)),
                Err(error) => argus_core::diagnostics::warn(
                    "taskbar monitor creation",
                    argus_core::diagnostics::io(&error),
                ),
            }
        }
    }

    fn all(&self) -> impl Iterator<Item = &Monitor> {
        std::iter::once(&self.lead).chain(self.more.iter().map(|(_, _, monitor)| monitor))
    }

    /// Has the monitors look at their taskbars now rather than at their
    /// next check.
    pub fn look(&self) {
        self.all().for_each(Monitor::look);
    }

    /// Has the leading monitor work out where it lies (`Monitor::wake`).
    pub fn wake(&self) {
        self.lead.wake();
    }

    pub fn power_changed(&self) {
        self.all().for_each(Monitor::power_changed);
    }

    /// Asks something of the monitor being moved along its taskbar, or of
    /// the one whose panel was opened, to begin.
    pub fn adjust(&self, ask: Adjust) {
        let slot = adjusting();
        self.more
            .iter()
            .find(|(_, of, _)| *of == slot)
            .map_or(&self.lead, |(_, _, monitor)| monitor)
            .adjust(ask);
    }

    /// A test's pointer (`Monitor::test_hover`).
    pub fn test_hover(&self, target: Option<Target>) {
        self.lead.test_hover(target);
    }

    /// New readings, as the monitors' metrics show them.
    pub fn readings(&self, groups: Vec<Group>, format: ValueFormat) {
        let groups = Arc::new(rounded(groups));
        self.all().for_each(|monitor| monitor.give(&groups, format));
    }

    /// Takes the monitors off the taskbars, waiting at most `wait` for them.
    pub fn close(&self, wait: Duration) {
        self.all().for_each(Monitor::leave);
        let until = Instant::now() + wait;
        for monitor in self.all() {
            monitor.gone(until.saturating_duration_since(Instant::now()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Told, front_of};
    use std::collections::BTreeMap;

    #[test]
    fn the_interface_asks_about_the_monitor_the_pointer_used_while_it_shows() {
        let at = |left: i32| Told {
            shown: Some([left, 0, left + 1, 1]),
            ..Told::default()
        };
        let mut told = BTreeMap::from([(0, at(0)), (1, at(1)), (2, at(2))]);
        let front = |told: &BTreeMap<u32, Told>, pointed| {
            front_of(told, pointed).and_then(|told| told.shown.map(|shown| shown[0]))
        };
        assert_eq!(front(&told, 2), Some(2));
        // Off its taskbar, or closed: the first that shows.
        told.insert(2, Told::default());
        assert_eq!(front(&told, 2), Some(0));
        told.remove(&2);
        assert_eq!(front(&told, 2), Some(0));
        told.insert(0, Told::default());
        assert_eq!(front(&told, 0), Some(1));
        assert!(front_of(&BTreeMap::new(), 0).is_none());
    }
}
