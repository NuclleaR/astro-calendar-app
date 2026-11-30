//! Pure view layout: periods, the time grid, month rows and agenda days
//! (FR-010, FR-013, FR-039, FR-041). Times are shown in the computer's time zone.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use astro_core::model::{Event, EventKind, EventTime, ViewKind};
use jiff::ToSpan;
use jiff::civil::{Date, DateTime, Time, Weekday};
use jiff::tz::TimeZone;

/// The days `[start, end)` that a view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub start: Date,
    pub end: Date,
}

impl Period {
    /// The number of days in the period.
    pub fn len(&self) -> usize {
        usize::try_from(self.start.until(self.end).map_or(0, |s| s.get_days())).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every day of the period in order.
    pub fn days(&self) -> impl Iterator<Item = Date> + use<> {
        let (start, len) = (self.start, self.len());
        (0..len).filter_map(move |i| start.checked_add(i64::try_from(i).ok()?.days()).ok())
    }

    fn index_of(&self, day: Date) -> Option<usize> {
        (self.start <= day && day < self.end)
            .then(|| self.start.until(day).ok())
            .flatten()
            .and_then(|s| usize::try_from(s.get_days()).ok())
    }
}

fn add_days(day: Date, n: i64) -> Date {
    day.checked_add(n.days()).unwrap_or(day)
}

/// The first day of the week that contains `day`.
pub fn week_start_of(day: Date, first: Weekday) -> Date {
    let back =
        (day.weekday().to_monday_zero_offset() - first.to_monday_zero_offset()).rem_euclid(7);
    add_days(day, -i64::from(back))
}

/// The days a view shows around `anchor`. The month view covers whole weeks; the agenda's first
/// load is the anchor's month (it grows while scrolling, FR-039).
pub fn period(view: ViewKind, anchor: Date, week_start: Weekday) -> Period {
    match view {
        ViewKind::Day => Period {
            start: anchor,
            end: add_days(anchor, 1),
        },
        ViewKind::Week => {
            let start = week_start_of(anchor, week_start);
            Period {
                start,
                end: add_days(start, 7),
            }
        }
        ViewKind::Month => Period {
            start: week_start_of(anchor.first_of_month(), week_start),
            end: add_days(week_start_of(anchor.last_of_month(), week_start), 7),
        },
        ViewKind::Agenda => {
            let start = anchor.first_of_month();
            Period {
                start,
                end: start.checked_add(1.month()).unwrap_or(start),
            }
        }
    }
}

/// The anchor after Previous (`forward = false`) or Next (FR-010; the agenda moves by a month,
/// FR-039).
pub fn step(view: ViewKind, anchor: Date, forward: bool) -> Date {
    let sign: i64 = if forward { 1 } else { -1 };
    match view {
        ViewKind::Day => add_days(anchor, sign),
        ViewKind::Week => add_days(anchor, 7 * sign),
        ViewKind::Month | ViewKind::Agenda => anchor.checked_add(sign.months()).unwrap_or(anchor),
    }
}

/// An event in local time.
struct Local {
    /// First and last day the event covers (inclusive).
    first: Date,
    last: Date,
    /// Local start and end for timed events.
    times: Option<(DateTime, DateTime)>,
}

impl Local {
    /// All-day events and timed events over more than one day sit in the all-day row (FR-013).
    fn in_day_row(&self) -> bool {
        self.times.is_none() || self.first != self.last
    }

    fn sort_start(&self) -> DateTime {
        self.times.map_or_else(
            || self.first.to_datetime(Time::midnight()),
            |(start, _)| start,
        )
    }
}

fn local(event: &Event, tz: &TimeZone) -> Option<Local> {
    if event.kind == EventKind::Master {
        return None;
    }
    match (event.start, event.end) {
        (EventTime::At(start), EventTime::At(end)) => {
            let start = tz.to_datetime(start);
            let end = tz.to_datetime(end).max(start);
            let last = if end > start {
                end.checked_sub(1.nanosecond())
                    .map_or(start.date(), |d| d.date())
            } else {
                start.date()
            };
            Some(Local {
                first: start.date(),
                last,
                times: Some((start, end)),
            })
        }
        (EventTime::Date(start), EventTime::Date(end)) => Some(Local {
            first: start,
            last: if end > start {
                end.yesterday().unwrap_or(start)
            } else {
                start
            },
            times: None,
        }),
        _ => None,
    }
}

/// A timed event in one day column of the week or day grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedBlock {
    /// Index into the events slice.
    pub event: usize,
    /// Day column, 0 for the period's first day.
    pub day: usize,
    /// Minutes after local midnight; `end_minute` is 1440 for an event that ends at midnight.
    pub start_minute: u32,
    pub end_minute: u32,
    /// Side-by-side position among overlapping events.
    pub column: usize,
    pub columns: usize,
}

/// A bar over day cells: the all-day row of the week view, or one week row of the month view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    pub event: usize,
    /// First cell and number of cells.
    pub first: usize,
    pub span: usize,
    /// Row inside the cells, 0 at the top.
    pub lane: usize,
}

#[derive(Debug, Default)]
pub struct TimeGrid {
    pub blocks: Vec<TimedBlock>,
    pub all_day: Vec<Bar>,
}

/// Lays out the week or day grid. `min_minutes` is the shortest block the view draws; two events
/// overlap when their drawn blocks do.
pub fn time_grid(events: &[Event], period: Period, tz: &TimeZone, min_minutes: u32) -> TimeGrid {
    let mut per_day: Vec<Vec<TimedBlock>> = vec![Vec::new(); period.len()];
    let mut bar_items = Vec::new();
    for (index, event) in events.iter().enumerate() {
        let Some(local) = local(event, tz) else {
            continue;
        };
        if local.in_day_row() {
            bar_items.extend(bar_item(index, &local, period));
            continue;
        }
        let (Some(day), Some((start, end))) = (period.index_of(local.first), local.times) else {
            continue;
        };
        let end_minute = if end.date() > start.date() {
            24 * 60
        } else {
            minute_of_day(end)
        };
        per_day[day].push(TimedBlock {
            event: index,
            day,
            start_minute: minute_of_day(start),
            end_minute,
            column: 0,
            columns: 1,
        });
    }
    let mut blocks = Vec::new();
    for mut day in per_day {
        assign_columns(&mut day, min_minutes);
        blocks.extend(day);
    }
    TimeGrid {
        blocks,
        all_day: lay_bars(bar_items),
    }
}

fn minute_of_day(time: DateTime) -> u32 {
    u32::try_from(i32::from(time.hour()) * 60 + i32::from(time.minute())).unwrap_or(0)
}

/// Overlapping blocks share a cluster; each takes the leftmost free column.
fn assign_columns(blocks: &mut [TimedBlock], min_minutes: u32) {
    blocks.sort_by_key(|b| (b.start_minute, Reverse(b.end_minute), b.event));
    let drawn_end = |b: &TimedBlock| b.end_minute.max(b.start_minute + min_minutes);
    let mut cluster_start = 0;
    let mut cluster_end = 0;
    let mut column_ends: Vec<u32> = Vec::new();
    for i in 0..blocks.len() {
        if i > cluster_start && blocks[i].start_minute >= cluster_end {
            finish_cluster(&mut blocks[cluster_start..i], column_ends.len());
            cluster_start = i;
            column_ends.clear();
        }
        let start = blocks[i].start_minute;
        let column = match column_ends.iter().position(|&end| end <= start) {
            Some(column) => column,
            None => {
                column_ends.push(0);
                column_ends.len() - 1
            }
        };
        let end = drawn_end(&blocks[i]);
        column_ends[column] = end;
        blocks[i].column = column;
        cluster_end = if i == cluster_start {
            end
        } else {
            cluster_end.max(end)
        };
    }
    let len = blocks.len();
    finish_cluster(&mut blocks[cluster_start..len], column_ends.len());
}

fn finish_cluster(cluster: &mut [TimedBlock], columns: usize) {
    for block in cluster {
        block.columns = columns.max(1);
    }
}

/// A bar before lane assignment.
struct BarItem {
    event: usize,
    first: usize,
    last: usize,
    /// Single-day timed events come after spanning events in a month cell.
    single_timed: bool,
    start: DateTime,
}

/// The part of `local` inside `period`, as cell indexes.
fn bar_item(event: usize, local: &Local, period: Period) -> Option<BarItem> {
    if local.last < period.start || local.first >= period.end {
        return None;
    }
    let first = period.index_of(local.first.max(period.start))?;
    let last = period.index_of(local.last.min(add_days(period.end, -1)))?;
    Some(BarItem {
        event,
        first,
        last,
        single_timed: !local.in_day_row(),
        start: local.sort_start(),
    })
}

fn lay_bars(mut items: Vec<BarItem>) -> Vec<Bar> {
    items.sort_by_key(|i| {
        (
            i.first,
            i.single_timed,
            Reverse(i.last - i.first),
            i.start,
            i.event,
        )
    });
    let mut lane_ends: Vec<usize> = Vec::new();
    items
        .into_iter()
        .map(|item| {
            let lane = match lane_ends.iter().position(|&end| end < item.first) {
                Some(lane) => lane,
                None => {
                    lane_ends.push(0);
                    lane_ends.len() - 1
                }
            };
            lane_ends[lane] = item.last;
            Bar {
                event: item.event,
                first: item.first,
                span: item.last - item.first + 1,
                lane,
            }
        })
        .collect()
}

/// One row of bars per week of a month period; every event is a bar, single-day timed events
/// span one cell (FR-013).
pub fn month_weeks(events: &[Event], period: Period, tz: &TimeZone) -> Vec<Vec<Bar>> {
    let locals: Vec<(usize, Local)> = events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| local(e, tz).map(|l| (i, l)))
        .collect();
    (0..period.len() / 7)
        .map(|week| {
            let start = add_days(period.start, i64::try_from(week * 7).unwrap_or(0));
            let row = Period {
                start,
                end: add_days(start, 7),
            };
            lay_bars(
                locals
                    .iter()
                    .filter_map(|(i, l)| bar_item(*i, l, row))
                    .collect(),
            )
        })
        .collect()
}

/// The agenda between `from` and `to` (exclusive): only days with events, each with its events
/// in display order: all-day row first, then by start (FR-039).
pub fn agenda_days(
    events: &[Event],
    from: Date,
    to: Date,
    tz: &TimeZone,
) -> Vec<(Date, Vec<usize>)> {
    let mut days: BTreeMap<Date, Vec<(bool, DateTime, usize)>> = BTreeMap::new();
    for (index, event) in events.iter().enumerate() {
        let Some(local) = local(event, tz) else {
            continue;
        };
        let key = (!local.in_day_row(), local.sort_start(), index);
        let mut day = local.first.max(from);
        while day <= local.last && day < to {
            days.entry(day).or_default().push(key);
            match day.tomorrow() {
                Ok(next) => day = next,
                Err(_) => break,
            }
        }
    }
    days.into_iter()
        .map(|(day, mut keys)| {
            keys.sort();
            (day, keys.into_iter().map(|(_, _, index)| index).collect())
        })
        .collect()
}
