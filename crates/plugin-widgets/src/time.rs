//! Local-time Clock and Calendar widgets.

use crate::frame::{
    CAPSULE_HEIGHT, CONTENT_TOP, Colors, Control, FRAME_INTERVAL, HeaderAction, Tween,
    WidgetElement, WidgetFrame, build_capsule, build_panel_header, fade, glyph, lerp,
};
use crate::{bind_mount, holidays, invalidate, lunar, read_theme, widget_descriptor};
use chrono::{Datelike, Local, NaiveDate, Timelike};
use pecofence_plugin_api::design::motion::{self, Curve};
use pecofence_plugin_api::design::{self, LayoutTracker};
use pecofence_plugin_api::*;
use serde::{Deserialize, Serialize};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CLOCK_PROVIDER: &str = "pecofence.clock";
pub const CALENDAR_PROVIDER: &str = "pecofence.calendar";
pub(crate) const PREVIOUS: u64 = 1;
pub(crate) const NEXT: u64 = 2;
pub(crate) const TODAY: u64 = 3;
pub(crate) const DAY_BASE: u64 = 1_000;

// Window-menu options (`PanelInstance::menu_items`).
pub(crate) const CLOCK_FACE_BASE: u64 = 10;
pub(crate) const CLOCK_WEIGHT_BASE: u64 = 20;
pub(crate) const CLOCK_DYNAMIC: u64 = 30;
pub(crate) const CLOCK_SECONDS: u64 = 31;
pub(crate) const CLOCK_12_HOUR: u64 = 32;
pub(crate) const CALENDAR_SUNDAY_FIRST: u64 = 33;
pub(crate) const CALENDAR_ANNOUNCEMENT: u64 = 34;

/// Clock numerals, like the iPhone lock screen's font choices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ClockFace {
    /// Serif numerals in the paper widgets' title face.
    #[default]
    Classic,
    /// Segoe UI Variable Display: clean grotesque, Light…Bold.
    Modern,
    /// Bahnschrift Condensed: tall, narrow DIN digits that fill the height.
    Digital,
}

impl ClockFace {
    const ALL: [ClockFace; 3] = [ClockFace::Classic, ClockFace::Modern, ClockFace::Digital];

    fn font(self) -> FontRole {
        match self {
            ClockFace::Classic => FontRole::Serif,
            ClockFace::Modern => FontRole::Display,
            ClockFace::Digital => FontRole::Condensed,
        }
    }

    /// Weights only apply to the variable system faces; the bundled serif ships one.
    fn has_weights(self) -> bool {
        self != ClockFace::Classic
    }

    /// Approximate digit advance in em, so numerals fit the width without measuring.
    fn digit_em(self) -> f32 {
        match self {
            ClockFace::Classic => 0.62,
            ClockFace::Modern => 0.58,
            ClockFace::Digital => 0.46,
        }
    }

    /// Share of the widget's height the numerals may take; narrow digits go taller.
    fn height_share(self) -> f32 {
        match self {
            ClockFace::Digital => 0.52,
            _ => 0.40,
        }
    }

    fn label(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (ClockFace::Classic, true) => "经典衬线",
            (ClockFace::Modern, true) => "现代",
            (ClockFace::Digital, true) => "数字窄体",
            (ClockFace::Classic, false) => "Classic serif",
            (ClockFace::Modern, false) => "Modern",
            (ClockFace::Digital, false) => "Digital",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ClockWeight {
    Light,
    Regular,
    #[default]
    Semibold,
    Bold,
}

impl ClockWeight {
    const ALL: [ClockWeight; 4] = [
        ClockWeight::Light,
        ClockWeight::Regular,
        ClockWeight::Semibold,
        ClockWeight::Bold,
    ];

    fn value(self) -> u16 {
        match self {
            ClockWeight::Light => 300,
            ClockWeight::Regular => 400,
            ClockWeight::Semibold => 600,
            ClockWeight::Bold => 700,
        }
    }

    fn label(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (ClockWeight::Light, true) => "细",
            (ClockWeight::Regular, true) => "常规",
            (ClockWeight::Semibold, true) => "中粗",
            (ClockWeight::Bold, true) => "粗",
            (ClockWeight::Light, false) => "Light",
            (ClockWeight::Regular, false) => "Regular",
            (ClockWeight::Semibold, false) => "Semibold",
            (ClockWeight::Bold, false) => "Bold",
        }
    }
}

/// Dynamic weight (after Android's lock-screen clock, which animates its variable
/// font's weight): when the time changes, the numerals start 300 units away from
/// their weight and settle back, stepping through the face's named weights.
fn pulse_weight(base: u16, progress: f32) -> u16 {
    let from = if base <= 400 { base + 300 } else { base - 300 } as f32;
    let weight = lerp(from, base as f32, progress.clamp(0.0, 1.0));
    ((weight / 100.0).round() * 100.0).clamp(100.0, 900.0) as u16
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WidgetConfig {
    pub show_seconds: bool,
    pub use_12_hour: bool,
    pub week_starts_on_sunday: bool,
    pub face: ClockFace,
    pub weight: ClockWeight,
    pub dynamic_weight: bool,
}

#[derive(Clone, Copy)]
enum Kind {
    Clock,
    Calendar,
}

pub struct ClockPlugin;
pub struct CalendarPlugin;

fn validate(config: &PanelConfig) -> Result<WidgetConfig> {
    if config.version != 1 {
        return Err(Error::Invalid("unsupported widget config version".into()));
    }
    serde_json::from_slice(&config.bytes).map_err(|error| Error::Invalid(error.to_string()))
}

fn create(kind: Kind, ctx: PluginContext, input: CreatePanel) -> Result<Box<dyn PanelInstance>> {
    let config = validate(&input.config)?;
    let theme = ctx.theme.with(|service| service.snapshot()).ok();
    Ok(Box::new(TimeWidget {
        ctx,
        key: input.key,
        mount: None,
        kind,
        config,
        month_offset: 0,
        selected_day: None,
        month_motion: None,
        last_time: None,
        pulse: None,
        chinese: true,
        theme,
        frame_revision: 0,
        layout_revision: 0,
        layout_tracker: LayoutTracker::default(),
        stopped: false,
    }))
}

impl PanelProvider for ClockPlugin {
    fn descriptor(&self) -> ProviderDescriptor {
        widget_descriptor(CLOCK_PROVIDER, "数字时钟", false)
    }

    fn validate(&self, config: &PanelConfig) -> Result<()> {
        validate(config).map(|_| ())
    }

    fn create(&self, ctx: PluginContext, input: CreatePanel) -> Result<Box<dyn PanelInstance>> {
        create(Kind::Clock, ctx, input)
    }
}

impl PanelProvider for CalendarPlugin {
    fn descriptor(&self) -> ProviderDescriptor {
        widget_descriptor(CALENDAR_PROVIDER, "日历", false)
    }

    fn validate(&self, config: &PanelConfig) -> Result<()> {
        validate(config).map(|_| ())
    }

    fn create(&self, ctx: PluginContext, input: CreatePanel) -> Result<Box<dyn PanelInstance>> {
        create(Kind::Calendar, ctx, input)
    }
}

pub(crate) struct TimeWidget {
    ctx: PluginContext,
    key: InstanceKey,
    mount: Option<MountKey>,
    kind: Kind,
    config: WidgetConfig,
    month_offset: i32,
    selected_day: Option<u32>,
    /// Month change in flight and its direction (-1 previous, 1 next).
    month_motion: Option<(Tween, f32)>,
    /// Clock: the time last drawn, and the dynamic-weight pulse it started.
    last_time: Option<String>,
    pulse: Option<Tween>,
    /// Language of the last frame, for menu labels.
    chinese: bool,
    theme: Option<Arc<ThemeSnapshot>>,
    frame_revision: u64,
    layout_revision: u64,
    layout_tracker: LayoutTracker,
    stopped: bool,
}

impl TimeWidget {
    /// Apply an option from the window menu and save it with the widget.
    fn set_config(&mut self, config: WidgetConfig) -> Result<PanelUpdate> {
        let bytes: Arc<[u8]> = serde_json::to_vec(&config)
            .map_err(|error| Error::Backend(error.to_string()))?
            .into();
        validate(&PanelConfig {
            version: 1,
            bytes: bytes.clone(),
        })?;
        self.config = config;
        self.pulse = None;
        self.layout_revision = self.layout_revision.saturating_add(1);
        Ok(PanelUpdate {
            commands: vec![HostCommand::Invalidate, HostCommand::PersistConfig(bytes)],
            relayout: false,
        })
    }

    fn menu_config(&self, action: u64) -> Option<WidgetConfig> {
        apply_menu_action(self.kind, self.config, action)
    }

    fn animate(&self) -> bool {
        self.theme.as_ref().is_none_or(|theme| theme.animations)
    }

    fn next_clock_wake(&self) -> Duration {
        let now = Local::now();
        let within_second = now.timestamp_subsec_millis() as u64;
        let millis = if self.config.show_seconds {
            1_000 - within_second
        } else {
            60_000 - now.second() as u64 * 1_000 - within_second
        };
        Duration::from_millis(millis + 25)
    }

    fn next_calendar_wake(&self) -> Duration {
        let now = Local::now();
        let next_day = now.date_naive().succ_opt();
        let millis = next_day
            .and_then(|date| date.and_hms_opt(0, 0, 0))
            .and_then(|midnight| {
                use chrono::TimeZone;
                Local.from_local_datetime(&midnight).earliest()
            })
            .map(|midnight| (midnight - now).num_milliseconds().max(0) as u64 + 25)
            .unwrap_or(3_600_000);
        // Recheck after resume and unusual timezone transitions even without a broadcast.
        Duration::from_millis(millis.min(3_600_000))
    }
}

impl PanelInstance for TimeWidget {
    fn initial_presentation(&self) -> Presentation {
        match self.kind {
            Kind::Clock => Presentation::Capsule,
            Kind::Calendar => Presentation::Compact,
        }
    }

    fn mount(&mut self, ctx: MountContext) -> Result<()> {
        bind_mount(self.key, &mut self.mount, ctx, "instance")
    }

    fn event(&mut self, event: PanelEvent) -> Result<PanelUpdate> {
        if self.stopped {
            return Err(Error::Closed);
        }
        match event {
            PanelEvent::Wake => Ok(invalidate()),
            PanelEvent::ThemeChanged { .. } => {
                self.theme = read_theme(&self.ctx);
                Ok(invalidate())
            }
            PanelEvent::Invoke { action, .. } if self.menu_config(action).is_some() => {
                let config = self.menu_config(action).unwrap_or(self.config);
                self.set_config(config)
            }
            PanelEvent::Invoke {
                action: CALENDAR_ANNOUNCEMENT,
                ..
            } if matches!(self.kind, Kind::Calendar) => {
                let (year, _) = month_for(Local::now().date_naive(), self.month_offset);
                let snapshot = holidays::snapshot();
                if let Some(url) = snapshot.year(year).and_then(|y| y.papers.first())
                    && let Some(navigation) = &self.ctx.navigation
                {
                    navigation.with(|service| {
                        service.open(
                            &self.ctx.scope,
                            ExternalTarget {
                                system: "China holiday announcement".into(),
                                https_uri: url.clone(),
                            },
                        )
                    })?;
                }
                Ok(PanelUpdate::default())
            }
            PanelEvent::Invoke { action, .. } if matches!(self.kind, Kind::Calendar) => {
                let before = self.month_offset;
                let changed = match action {
                    PREVIOUS if self.month_offset > -1_200 => {
                        self.month_offset -= 1;
                        self.selected_day = None;
                        true
                    }
                    NEXT if self.month_offset < 1_200 => {
                        self.month_offset += 1;
                        self.selected_day = None;
                        true
                    }
                    TODAY => {
                        self.month_offset = 0;
                        self.selected_day = Some(Local::now().day());
                        true
                    }
                    day if (DAY_BASE + 1..=DAY_BASE + 31).contains(&day) => {
                        self.selected_day = Some((day - DAY_BASE) as u32);
                        true
                    }
                    _ => false,
                };
                if changed {
                    if self.month_offset != before {
                        let direction = (self.month_offset - before).signum() as f32;
                        self.month_motion =
                            Tween::start(motion::FAST, Curve::Decelerate, self.animate())
                                .map(|tween| (tween, direction));
                    }
                    self.layout_revision = self.layout_revision.saturating_add(1);
                    Ok(invalidate())
                } else {
                    Ok(PanelUpdate::default())
                }
            }
            _ => Ok(PanelUpdate::default()),
        }
    }

    fn prepare_frame(&mut self, input: FrameInput) -> Result<Rc<dyn PreparedFrame>> {
        let mount_key = self.mount.ok_or(Error::Closed)?;
        self.frame_revision = self.frame_revision.checked_add(1).ok_or(Error::Exhausted)?;
        let mut frame =
            WidgetFrame::new(mount_key, self.frame_revision, self.layout_revision, input);
        let colors = match self.kind {
            Kind::Clock => Colors::paper(self.theme.as_deref()),
            Kind::Calendar => Colors::paper(self.theme.as_deref()),
        };
        let chinese = input.locale.starts_with("zh");
        self.chinese = chinese;
        match self.kind {
            Kind::Clock => {
                let now = Instant::now();
                let (time, _) = clock_text(self.config, Local::now(), chinese);
                if self.last_time.as_ref().is_some_and(|last| *last != time)
                    && self.config.dynamic_weight
                    && self.config.face.has_weights()
                {
                    self.pulse = Tween::start(motion::SLOW * 2, Curve::Decelerate, self.animate());
                }
                self.last_time = Some(time);
                if self.pulse.is_some_and(|tween| tween.done(now)) {
                    self.pulse = None;
                }
                let base = self.config.weight.value();
                let weight = self
                    .pulse
                    .map_or(base, |tween| pulse_weight(base, tween.progress(now)));
                build_clock(&mut frame, self.config, colors, chinese, weight)
            }
            Kind::Calendar => {
                let now = Instant::now();
                if self.month_motion.is_some_and(|(tween, _)| tween.done(now)) {
                    self.month_motion = None;
                }
                build_calendar(
                    &mut frame,
                    self.config,
                    self.month_offset,
                    self.selected_day,
                    colors,
                    chinese,
                    Local::now().date_naive(),
                    self.month_motion
                        .map_or(MonthMotion::REST, |(tween, direction)| MonthMotion {
                            progress: tween.progress(now),
                            direction,
                        }),
                )
            }
        }
        let frame = frame.finish(&mut self.layout_tracker)?;
        Ok(Rc::new(frame))
    }

    fn unmount(&mut self, key: MountKey) {
        if self.mount == Some(key) {
            self.mount = None;
        }
    }

    fn begin_stop(&mut self, _reason: StopReason) {
        self.stopped = true;
        self.mount = None;
    }

    fn next_wake_after(&self) -> Option<Duration> {
        if self.stopped {
            return None;
        }
        if self.month_motion.is_some() || self.pulse.is_some() {
            return Some(FRAME_INTERVAL);
        }
        Some(match self.kind {
            Kind::Clock => self.next_clock_wake(),
            Kind::Calendar => self.next_calendar_wake(),
        })
    }

    fn menu_items(&self) -> Vec<PanelMenuItem> {
        let mut items = menu_items_for(self.kind, self.config, self.chinese);
        if matches!(self.kind, Kind::Calendar) {
            let zh = self.chinese;
            let (year, _) = month_for(Local::now().date_naive(), self.month_offset);
            let snapshot = holidays::snapshot();
            let schedule = snapshot.year(year);
            let status = match schedule {
                Some(y) => match y.checked_on {
                    Some(date) => {
                        if zh {
                            format!("放假数据更新于 {date}")
                        } else {
                            format!("Holiday data checked {date}")
                        }
                    }
                    None => {
                        if zh {
                            format!("{year}年放假安排 · 内置数据")
                        } else {
                            format!("{year} holidays · Built in")
                        }
                    }
                },
                None => {
                    if zh {
                        format!("暂无{year}年放假安排")
                    } else {
                        format!("No {year} holiday data")
                    }
                }
            };
            let group = Some(
                if zh {
                    "中国节假日"
                } else {
                    "China holidays"
                }
                .into(),
            );
            items.push(PanelMenuItem {
                submenu: group.clone(),
                label: status,
                action: 0,
                checked: false,
                enabled: false,
            });
            items.push(PanelMenuItem {
                submenu: group.clone(),
                label: "NateScarlet/holiday-cn".into(),
                action: 0,
                checked: false,
                enabled: false,
            });
            items.push(PanelMenuItem {
                submenu: group,
                label: if zh {
                    "查看国务院放假通知"
                } else {
                    "Open official announcement"
                }
                .into(),
                action: CALENDAR_ANNOUNCEMENT,
                checked: false,
                enabled: schedule.is_some() && self.ctx.navigation.is_some(),
            });
        }
        items
    }
}

/// Window-menu options for a clock or calendar (`PanelInstance::menu_items`).
fn menu_items_for(kind: Kind, config: WidgetConfig, zh: bool) -> Vec<PanelMenuItem> {
    let item = |submenu: Option<&str>, label: &str, action, checked, enabled| PanelMenuItem {
        submenu: submenu.map(str::to_string),
        label: label.to_string(),
        action,
        checked,
        enabled,
    };
    match kind {
        Kind::Clock => {
            let c = config;
            let face_menu = if zh { "表盘样式" } else { "Clock face" };
            let weight_menu = if zh { "字重" } else { "Weight" };
            let mut items: Vec<PanelMenuItem> = ClockFace::ALL
                .iter()
                .enumerate()
                .map(|(i, face)| {
                    item(
                        Some(face_menu),
                        face.label(zh),
                        CLOCK_FACE_BASE + i as u64,
                        c.face == *face,
                        true,
                    )
                })
                .collect();
            items.extend(ClockWeight::ALL.iter().enumerate().map(|(i, weight)| {
                item(
                    Some(weight_menu),
                    weight.label(zh),
                    CLOCK_WEIGHT_BASE + i as u64,
                    c.weight == *weight,
                    c.face.has_weights(),
                )
            }));
            items.push(item(
                None,
                if zh { "动态字重" } else { "Dynamic weight" },
                CLOCK_DYNAMIC,
                c.dynamic_weight,
                c.face.has_weights(),
            ));
            items.push(item(
                None,
                if zh { "显示秒" } else { "Show seconds" },
                CLOCK_SECONDS,
                c.show_seconds,
                true,
            ));
            items.push(item(
                None,
                if zh { "12 小时制" } else { "12-hour clock" },
                CLOCK_12_HOUR,
                c.use_12_hour,
                true,
            ));
            items
        }
        Kind::Calendar => vec![item(
            None,
            if zh {
                "一周从周日开始"
            } else {
                "Week starts on Sunday"
            },
            CALENDAR_SUNDAY_FIRST,
            config.week_starts_on_sunday,
            true,
        )],
    }
}

/// The configuration a window-menu option produces; `None` for other actions.
fn apply_menu_action(kind: Kind, mut config: WidgetConfig, action: u64) -> Option<WidgetConfig> {
    match (kind, action) {
        (Kind::Clock, a) if (CLOCK_FACE_BASE..CLOCK_FACE_BASE + 3).contains(&a) => {
            config.face = ClockFace::ALL[(a - CLOCK_FACE_BASE) as usize];
        }
        (Kind::Clock, a) if (CLOCK_WEIGHT_BASE..CLOCK_WEIGHT_BASE + 4).contains(&a) => {
            config.weight = ClockWeight::ALL[(a - CLOCK_WEIGHT_BASE) as usize];
        }
        (Kind::Clock, CLOCK_DYNAMIC) => config.dynamic_weight = !config.dynamic_weight,
        (Kind::Clock, CLOCK_SECONDS) => config.show_seconds = !config.show_seconds,
        (Kind::Clock, CLOCK_12_HOUR) => config.use_12_hour = !config.use_12_hour,
        (Kind::Calendar, CALENDAR_SUNDAY_FIRST) => {
            config.week_starts_on_sunday = !config.week_starts_on_sunday
        }
        _ => return None,
    }
    Some(config)
}

fn clock_text(
    config: WidgetConfig,
    now: chrono::DateTime<Local>,
    chinese: bool,
) -> (String, String) {
    let time = match (config.use_12_hour, config.show_seconds) {
        (true, true) => now.format("%-I:%M:%S"),
        (true, false) => now.format("%-I:%M"),
        (false, true) => now.format("%H:%M:%S"),
        (false, false) => now.format("%H:%M"),
    }
    .to_string();
    let today = now.date_naive();
    let mut date = if chinese {
        describe_day(today, true)
    } else {
        today.format("%A, %B %-d").to_string()
    };
    if chinese && let Some(lunar) = lunar::describe(today) {
        date = format!("{date} · {lunar}");
    }
    if config.use_12_hour {
        let meridiem = match (now.hour() < 12, chinese) {
            (true, true) => "上午",
            (false, true) => "下午",
            (true, false) => "AM",
            (false, false) => "PM",
        };
        date = format!("{meridiem} · {date}");
    }
    (time, date)
}

/// Paper clock: large serif numerals sized from the cells the widget spans, a short
/// terracotta rule, and the date (with the lunar date in Chinese). One row is a
/// capsule with the time and, when there is room, the date beside it.
fn build_clock(
    frame: &mut WidgetFrame,
    config: WidgetConfig,
    colors: Colors,
    chinese: bool,
    weight: u16,
) {
    frame.ground(colors);
    let (time, date) = clock_text(config, Local::now(), chinese);
    let v = frame.viewport;
    let inset = design::CONTENT_INSET + 4.0;
    let width = (v.w - inset * 2.0).max(0.0);
    if v.h < CAPSULE_HEIGHT {
        let show_date = v.w >= 300.0;
        let time_size = (v.h * 0.5).clamp(design::BODY, 32.0);
        let face = config.face;
        let time_w = if show_date { width * 0.4 } else { width };
        frame.add(
            WidgetElement::text(
                1,
                RectDip {
                    x: v.x + inset,
                    y: v.y,
                    w: time_w,
                    h: v.h,
                },
                time,
                time_size,
                weight,
                colors.primary,
            )
            .font(face.font())
            .align(TextAlign::MiddleLeading),
        );
        if show_date {
            frame.add(
                WidgetElement::text(
                    2,
                    RectDip {
                        x: v.x + inset + time_w,
                        y: v.y,
                        w: (width - time_w).max(0.0),
                        h: v.h,
                    },
                    date,
                    design::CAPTION,
                    400,
                    colors.secondary,
                )
                .align(TextAlign::MiddleLeading),
            );
        }
        return;
    }
    // Numerals fill the height they are given without outgrowing the width; narrow
    // faces get taller numerals in the same cells.
    let face = config.face;
    let digits = time.chars().count().max(4) as f32;
    let time_size = (v.h * face.height_share())
        .min(width / (digits * face.digit_em()))
        .clamp(28.0, 140.0);
    let time_h = (time_size * 1.2).ceil();
    let rule_gap = (time_size * 0.08).clamp(4.0, 10.0);
    let date_h = 20.0;
    let block = time_h + rule_gap + 3.0 + rule_gap + date_h;
    let top = v.y + ((v.h - block) / 2.0).max(8.0);
    frame.add(
        WidgetElement::text(
            1,
            RectDip {
                x: v.x + inset,
                y: top,
                w: width,
                h: time_h,
            },
            time,
            time_size,
            weight,
            colors.primary,
        )
        .font(face.font())
        .align(TextAlign::MiddleLeading),
    );
    let rule_y = top + time_h + rule_gap;
    frame.add(
        WidgetElement::text(
            3,
            RectDip {
                x: v.x + inset + 2.0,
                y: rule_y,
                w: 32.0_f32.min(width),
                h: 3.0,
            },
            "",
            design::CAPTION,
            400,
            colors.accent,
        )
        .role("presentation")
        .fill(Some(colors.accent), 1.5),
    );
    frame.add(
        WidgetElement::text(
            2,
            RectDip {
                x: v.x + inset + 2.0,
                y: rule_y + 3.0 + rule_gap,
                w: width,
                h: date_h,
            },
            date,
            design::CAPTION,
            400,
            colors.secondary,
        )
        .align(TextAlign::MiddleLeading),
    );
}

const MONTHS_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn describe_day(date: NaiveDate, chinese: bool) -> String {
    if chinese {
        let weekday = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"]
            [date.weekday().num_days_from_monday() as usize];
        format!("{}月{}日 {weekday}", date.month(), date.day())
    } else {
        date.format("%a, %b %-d").to_string()
    }
}

/// Month-change entrance: the grid fades in while the title slides from the
/// direction of travel (Fluent FAST, decelerate).
#[derive(Clone, Copy)]
pub(crate) struct MonthMotion {
    progress: f32,
    direction: f32,
}

impl MonthMotion {
    const REST: Self = Self {
        progress: 1.0,
        direction: 0.0,
    };
}

#[allow(clippy::too_many_arguments)]
fn build_calendar(
    frame: &mut WidgetFrame,
    config: WidgetConfig,
    offset: i32,
    selected_day: Option<u32>,
    colors: Colors,
    chinese: bool,
    today: NaiveDate,
    motion: MonthMotion,
) {
    build_calendar_with_data(
        frame,
        config,
        offset,
        selected_day,
        colors,
        chinese,
        today,
        motion,
        &holidays::snapshot(),
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_calendar_with_data(
    frame: &mut WidgetFrame,
    config: WidgetConfig,
    offset: i32,
    selected_day: Option<u32>,
    colors: Colors,
    chinese: bool,
    today: NaiveDate,
    motion: MonthMotion,
    holiday_data: &holidays::CalendarData,
) {
    frame.ground(colors);
    if frame.viewport.h < CAPSULE_HEIGHT {
        let summary = match (chinese, lunar::describe(today)) {
            (true, Some(lunar)) => format!("{} · {lunar}", describe_day(today, true)),
            (true, None) => describe_day(today, true),
            (false, _) => describe_day(today, false),
        };
        let status = holiday_data.description(today, chinese);
        let summary = format!("{status} · {summary}");
        build_capsule(frame, summary, Some(TODAY), None, colors);
        return;
    }
    let (year, month) = month_for(today, offset);
    let Some(first) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return;
    };
    let selected = selected_day.and_then(|day| first.with_day(day));
    // Below this width the month title would be squeezed by text buttons.
    let narrow = frame.viewport.w < 300.0;
    let meta = match selected {
        Some(date) if date != today => {
            if chinese {
                match lunar::describe(date) {
                    Some(lunar) => format!("已选 {} · {lunar}", describe_day(date, true)),
                    None => format!("已选 {}", describe_day(date, true)),
                }
            } else {
                format!("Selected · {}", describe_day(date, false))
            }
        }
        _ if chinese => match lunar::describe(today) {
            Some(lunar) => format!("今天 {} · {lunar}", describe_day(today, true)),
            None => format!("今天 {}", describe_day(today, true)),
        },
        _ => format!("Today · {}", describe_day(today, false)),
    };
    // Prioritise work/rest information so it survives caption ellipsis at narrow widths.
    let focus = selected.unwrap_or(today);
    let status = if selected.is_some() || (year == today.year() && month == today.month()) {
        Some(holiday_data.description(focus, chinese))
    } else if holiday_data.year(year).is_none() {
        Some(if chinese {
            format!("暂无{year}年放假安排")
        } else {
            format!("No {year} holiday data")
        })
    } else {
        None
    };
    let meta = status.map_or_else(|| meta.clone(), |status| format!("{status} · {meta}"));
    build_panel_header(
        frame,
        if chinese {
            format!("{year}年{month}月")
        } else {
            format!("{} {year}", MONTHS_EN[month as usize - 1])
        },
        meta,
        &[
            HeaderAction {
                id: 2 + PREVIOUS,
                content: Control::Icon(
                    glyph::CHEVRON_LEFT,
                    if chinese {
                        "上个月"
                    } else {
                        "Previous month"
                    },
                ),
                kind: design::ButtonKind::Flat,
                action: Some(PREVIOUS),
                width: design::CONTROL_HEIGHT,
            },
            HeaderAction {
                id: 2 + TODAY,
                content: if narrow {
                    Control::Icon(glyph::CALENDAR_DAY, if chinese { "今天" } else { "Today" })
                } else {
                    Control::Text(if chinese { "今天" } else { "Today" })
                },
                kind: design::ButtonKind::Accent,
                action: Some(TODAY),
                width: if narrow {
                    design::CONTROL_HEIGHT
                } else if chinese {
                    56.0
                } else {
                    64.0
                },
            },
            HeaderAction {
                id: 2 + NEXT,
                content: Control::Icon(
                    glyph::CHEVRON_RIGHT,
                    if chinese { "下个月" } else { "Next month" },
                ),
                kind: design::ButtonKind::Flat,
                action: Some(NEXT),
                width: design::CONTROL_HEIGHT,
            },
        ],
        colors,
    );
    let opacity = lerp(0.15, 1.0, motion.progress);
    let slide = frame
        .scale
        .value(motion.direction * 16.0 * (1.0 - motion.progress));
    if let Some(title) = frame.nodes.iter_mut().find(|node| node.id == 1) {
        title.rect.x += slide;
        title.style.foreground = fade(title.style.foreground, opacity);
    }
    let v = frame.viewport;
    let pad = 12.0;
    let width = (v.w - pad * 2.0).max(0.0);
    let cell_w = width / 7.0;
    let labels = if chinese && config.week_starts_on_sunday {
        ["日", "一", "二", "三", "四", "五", "六"]
    } else if chinese {
        ["一", "二", "三", "四", "五", "六", "日"]
    } else if config.week_starts_on_sunday {
        ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]
    } else {
        ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
    };
    let grid_y = v.y + CONTENT_TOP;
    for (col, label) in labels.iter().enumerate() {
        let weekday = if config.week_starts_on_sunday {
            (col + 6) % 7
        } else {
            col
        };
        frame.add(
            WidgetElement::text(
                10 + weekday as u64,
                RectDip {
                    x: v.x + pad + col as f32 * cell_w,
                    y: grid_y,
                    w: cell_w,
                    h: 24.0,
                },
                *label,
                design::CAPTION,
                600,
                colors.secondary,
            )
            .role("columnheader")
            .align(TextAlign::Center),
        );
    }
    let lead = if config.week_starts_on_sunday {
        first.weekday().num_days_from_sunday() as usize
    } else {
        first.weekday().num_days_from_monday() as usize
    };
    // A fixed six-week grid keeps every month at the same geometry; days from the
    // adjacent months fill the gaps as quiet, non-interactive context.
    let days_y = grid_y + 26.0;
    let row_h = ((v.y + v.h - 10.0 - days_y).max(0.0) / 6.0).min(48.0);
    // Chinese locales add the lunar day, solar term or festival under each date
    // (DeskBox "Glance"); the cell becomes a rounded tile to fit two lines.
    let lunar_cells = chinese && row_h >= 38.0 && cell_w >= 34.0;
    let diameter = (cell_w.min(row_h) - 4.0).clamp(0.0, 40.0);
    for slot in 0..42usize {
        let Some(date) =
            first.checked_add_signed(chrono::Duration::days(slot as i64 - lead as i64))
        else {
            continue;
        };
        let (col, row) = (slot % 7, slot / 7);
        let rect = if lunar_cells {
            RectDip {
                x: v.x + pad + col as f32 * cell_w + 2.0,
                y: days_y + row as f32 * row_h + 2.0,
                w: cell_w - 4.0,
                h: row_h - 4.0,
            }
        } else {
            RectDip {
                x: v.x + pad + col as f32 * cell_w + (cell_w - diameter) / 2.0,
                y: days_y + row as f32 * row_h + (row_h - diameter) / 2.0,
                w: diameter,
                h: diameter,
            }
        };
        let radius = if lunar_cells { 10.0 } else { diameter / 2.0 };
        let name = format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day());
        let in_month = date.year() == year && date.month() == month;
        let is_today = in_month && date == today;
        let is_selected = in_month && selected == Some(date);
        let (foreground, fill) = if !in_month {
            (colors.faint(), None)
        } else if is_today && !colors.high_contrast {
            (colors.panel, Some(colors.accent))
        } else if is_today || is_selected {
            (colors.accent_ink, Some(colors.accent_wash()))
        } else {
            (colors.primary, None)
        };
        let (foreground, fill) = (fade(foreground, opacity), fill.map(|c| fade(c, opacity)));
        let weight = if is_today || is_selected { 600 } else { 400 };
        let id = calendar_day_id(date);
        let number = date.day().to_string();
        let element = if lunar_cells {
            WidgetElement::text(id, rect, "", design::BODY, weight, foreground)
        } else {
            WidgetElement::text(id, rect, &number, design::BODY, weight, foreground)
                .align(TextAlign::Center)
        };
        if in_month {
            frame.add(
                element
                    .role("button")
                    .fill(fill, radius)
                    .action(Some(DAY_BASE + date.day() as u64)),
            );
        } else {
            frame.add(element);
        }
        let holiday = holiday_data.day(date);
        let accessible = holiday.map_or(name.clone(), |_| {
            format!("{name} · {}", holiday_data.description(date, chinese))
        });
        frame.set_last_accessible_name(accessible);
        if is_selected
            && colors.high_contrast
            && let Some(node) = frame.nodes.last_mut()
        {
            node.style.stroke = Some(pecofence_plugin_api::StrokeStyle {
                rgba: colors.primary,
                width: 2.0,
            });
        }
        if let Some(holiday) = holiday {
            let (ink, fill) = if is_today && !colors.high_contrast {
                (colors.panel, None)
            } else if !in_month {
                (colors.faint(), None)
            } else if holiday.is_off_day {
                (colors.accent_ink, Some(colors.accent_wash()))
            } else {
                (colors.secondary, None)
            };
            let labeled = rect.w >= 40.0 && rect.h >= 28.0;
            let side = if labeled { 12.0 } else { 3.0 };
            let badge = RectDip {
                x: rect.x + rect.w - side - 1.0,
                y: rect.y + 1.0,
                w: side,
                h: side,
            };
            frame.add(
                WidgetElement::text(
                    (4 << 32) | (id & 0xFFFF_FFFF),
                    badge,
                    if labeled {
                        if holiday.is_off_day { "休" } else { "班" }
                    } else {
                        ""
                    },
                    9.0,
                    600,
                    fade(ink, opacity),
                )
                .parent(id)
                .role("presentation")
                .align(TextAlign::Center)
                .fill(
                    if labeled {
                        fill.map(|c| fade(c, opacity))
                    } else {
                        Some(fade(ink, opacity))
                    },
                    if labeled { 3.0 } else { 1.5 },
                ),
            );
            frame.set_last_accessible_name(String::new());
            if labeled
                && (!holiday.is_off_day || colors.high_contrast)
                && let Some(node) = frame.nodes.last_mut()
            {
                node.style.stroke = Some(StrokeStyle {
                    rgba: fade(ink, opacity),
                    width: 0.7,
                });
            }
        }
        if !lunar_cells {
            continue;
        }
        let split = rect.h * 0.56;
        frame.add(
            WidgetElement::text(
                (2 << 32) | (id & 0xFFFF_FFFF),
                RectDip {
                    y: rect.y + 2.0,
                    h: split - 2.0,
                    ..rect
                },
                number,
                design::BODY,
                weight,
                foreground,
            )
            .parent(id)
            .role("presentation")
            .align(TextAlign::Center),
        );
        if let Some(note) = lunar::day_note(date) {
            let ink = if is_today && !colors.high_contrast {
                fade(colors.panel, 0.85)
            } else if note.highlight && in_month {
                colors.accent_ink
            } else {
                colors.faint()
            };
            frame.add(
                WidgetElement::text(
                    (3 << 32) | (id & 0xFFFF_FFFF),
                    RectDip {
                        y: rect.y + split - 2.0,
                        h: rect.h - split,
                        ..rect
                    },
                    note.text,
                    10.0,
                    400,
                    fade(ink, opacity),
                )
                .parent(id)
                .align(TextAlign::Center),
            );
        }
    }
}

// Chrono's supported civil dates fit in i32 days; preserve all signed bits.
fn calendar_day_id(date: NaiveDate) -> u64 {
    (1 << 32) | u64::from(date.num_days_from_ce() as u32)
}

fn month_for(today: NaiveDate, offset: i32) -> (i32, u32) {
    let index = today.year() * 12 + today.month0() as i32 + offset;
    (index.div_euclid(12), (index.rem_euclid(12) + 1) as u32)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
