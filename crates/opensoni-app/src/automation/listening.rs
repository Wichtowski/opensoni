//! The listening log: how long and how loud, day by day.

use gpui::{AnyElement, Context, div, prelude::*, rgb};
use opensoni_desktop::listening::{self, Date, Day};

use super::{feature, small_row};
use crate::panel::Panel;
use crate::theme;

/// How many of the latest days to show.
const DAYS: usize = 7;

impl Panel {
    pub(super) fn listening_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ui = &self.automation;
        let on = ui.config.listening_log;
        let log = &ui.view.listening;
        let explanation = if let Some(problem) = &ui.view.listening_problem {
            problem.clone()
        } else if on && log.is_empty() {
            "On. It starts to count when something plays to the headphones".into()
        } else {
            "Note how long and how loud you listen. It stays on this computer".into()
        };
        let mut rows = vec![feature(
            "listening-log",
            "Listening log",
            explanation,
            ui.view.sound_problem.as_deref(),
            on,
            |config| config.listening_log ^= true,
            cx,
        )];
        // Also while it's off, so that it can still be cleared.
        if !log.is_empty() {
            let today = listening::today();
            let days = log.iter().rev().take(DAYS).map(|(date, day)| {
                let amount = div().min_w_0().text_sm().text_color(rgb(theme::MUTED));
                small_row(day_name(*date, today), amount.child(describe(day)))
            });
            rows.push(
                div()
                    .id("listening-days")
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(days)
                    .into_any_element(),
            );
            rows.push(self.clear_row(cx));
        }
        rows
    }

    /// Asks once more, since nothing brings the log back.
    fn clear_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let pill = |id: &'static str, label, ask: bool, cx: &mut Context<Self>| {
            theme::pill(id, label, false, true).on_click(cx.listener(move |panel, _, _, cx| {
                panel.automation.ask_to_clear = ask;
                cx.notify();
            }))
        };
        let buttons = if self.automation.ask_to_clear {
            let clear = cx.listener(|panel, _, _, cx| {
                panel.automation.ask_to_clear = false;
                if let Some(clear) = &panel.automation.clear_listening {
                    let _ = clear.send(());
                }
                cx.notify();
            });
            theme::pills()
                .child(pill("keep-log", "Keep it", false, cx))
                .child(theme::pill("clear-log", "Clear", false, true).on_click(clear))
        } else {
            theme::pills().child(pill("ask-to-clear", "Clear…", true, cx))
        };
        theme::row(
            "Clear the log",
            Some("Forgets every day, not just these".into()),
            buttons,
        )
        .into_any_element()
    }
}

fn day_name(date: Date, today: Date) -> String {
    if date == today {
        "Today".into()
    } else if today.yesterday().is_ok_and(|yesterday| date == yesterday) {
        "Yesterday".into()
    } else if date.year() == today.year() {
        date.strftime("%a %-d %b").to_string()
    } else {
        date.strftime("%-d %b %Y").to_string()
    }
}

fn describe(day: &Day) -> String {
    let minutes = day.seconds / 60;
    let time = match (minutes / 60, minutes % 60) {
        (0, 0) => "Under a minute".into(),
        (0, minutes) => format!("{minutes} min"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    };
    let Some(loudness) = day.loudness else {
        return time;
    };
    format!(
        "{time}, {:.0} dB on average, up to {} dB",
        loudness.average_db, loudness.peak_db
    )
}

#[cfg(test)]
mod tests {
    use opensoni_desktop::listening::Loudness;

    use super::*;

    #[test]
    fn days_have_everyday_names() {
        let today = "2027-01-02".parse().unwrap();
        let name = |date: &str| day_name(date.parse().unwrap(), today);
        assert_eq!(name("2027-01-02"), "Today");
        assert_eq!(name("2027-01-01"), "Yesterday");
        assert_eq!(name("2026-12-31"), "31 Dec 2026");
        let today = "2026-12-24".parse().unwrap();
        assert_eq!(day_name("2026-12-06".parse().unwrap(), today), "Sun 6 Dec");
    }

    #[test]
    fn a_day_reads_like_a_sentence() {
        let quiet = |seconds| {
            describe(&Day {
                seconds,
                loudness: None,
            })
        };
        assert_eq!(quiet(59), "Under a minute");
        assert_eq!(quiet(45 * 60 + 59), "45 min");
        assert_eq!(quiet(2 * 3600 + 5 * 60), "2 h 5 min");
        let day = Day {
            seconds: 3600,
            loudness: Some(Loudness {
                seconds: 3540,
                average_db: 67.6,
                peak_db: 81,
            }),
        };
        assert_eq!(describe(&day), "1 h 0 min, 68 dB on average, up to 81 dB");
    }
}
