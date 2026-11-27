#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod engine;
mod platform;
mod updater;

use config::Config;
use engine::{Command, Event, NAMES};
use iced::{
    widget::{
        button, checkbox, column, container, mouse_area, row, scrollable, text, text_editor,
        text_input, Space,
    },
    window, Color, Element, Font, Length, Subscription, Task, Theme,
};
use std::{
    collections::VecDeque,
    sync::mpsc::{Receiver, Sender},
    time::{Duration, Instant},
};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem},
    Icon, TrayIcon, TrayIconBuilder,
};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Page {
    Dashboard,
    Logs,
    Settings,
    Writing,
}
#[derive(Debug, Clone)]
enum Message {
    Tick,
    WindowOpened(window::Id),
    WindowClose(window::Id),
    Resized(iced::Size),
    EditNote(text_editor::Action),
    HoverCard(usize, bool),
    HoverBrand(bool),
    Frame(Instant),
    Page(Page),
    Start(usize),
    Stop(usize),
    StartEnabled,
    Save,
    Field(String, String),
    Toggle(usize, bool),
    SignIn(bool),
    AutoUpdate(bool),
    SkipTls(bool),
    CheckUpdate,
    InstallUpdate,
    Quit,
    ConfirmForce,
    ForceQuit,
    ToggleFocus,
}

struct App {
    config: Config,
    draft: Config,
    page: Page,
    window: Option<window::Id>,
    opening: bool,
    width: f32,
    note: text_editor::Content,
    previous_page: Page,
    cards: [CardMotion; 6],
    brand_hovered: bool,
    status: [String; 4],
    logs: VecDeque<String>,
    commands: Sender<Command>,
    events: Receiver<Event>,
    _tray: TrayIcon,
    open_id: tray_icon::menu::MenuId,
    quit_id: tray_icon::menu::MenuId,
    update_text: String,
    update_available: bool,
    force_confirmation: bool,
}

fn main() {
    if let Err(error) = run() {
        platform::notify_blocking(&format!("Could not start TrayPilot: {error:#}"));
    }
}

fn run() -> anyhow::Result<()> {
    let _guard = match platform::Instance::acquire() {
        Ok(guard) => guard,
        Err(e) => {
            platform::notify_blocking(&e.to_string());
            return Ok(());
        }
    };
    let config = match Config::load().and_then(|c| {
        c.validate()?;
        Ok(c)
    }) {
        Ok(c) => c,
        Err(e) => {
            platform::notify_blocking(&format!("Could not load settings: {e:#}"));
            return Ok(());
        }
    };
    let args: Vec<_> = std::env::args().collect();
    let tray_only = args.iter().any(|s| s == "--tray" || s == "--resume");
    let resume = args.iter().any(|s| s == "--resume");
    let (commands, events) = engine::spawn(config.clone(), tray_only && !resume, resume);
    let menu = Menu::new();
    let open = MenuItem::new("Open TrayPilot", true, None);
    let quit = MenuItem::new("Quit (stop app-owned processes)", true, None);
    menu.append_items(&[&open, &quit])?;
    let mut rgba = vec![0u8; 32 * 32 * 4];
    for y in 0..32 {
        for x in 0..32 {
            let i = (y * 32 + x) * 4;
            let mark = ((8..=15).contains(&x) && (y as i32 - 16).abs() == (x as i32 - 8))
                || ((17..=24).contains(&x) && (23..=25).contains(&y));
            rgba[i..i + 4].copy_from_slice(if mark {
                &[235, 245, 255, 255]
            } else {
                &[22, 79, 99, 255]
            });
        }
    }
    let tray = TrayIconBuilder::new()
        .with_tooltip("TrayPilot — open the menu for status")
        .with_icon(Icon::from_rgba(rgba, 32, 32)?)
        .with_menu(Box::new(menu))
        .build()?;
    iced::daemon(App::title, App::update, App::view)
        .subscription(App::subscription)
        .default_font(Font::with_name("Inter"))
        .theme(|_, _| Theme::Light)
        .run_with(move || {
            let mut app = App {
                draft: config.clone(),
                config,
                page: Page::Dashboard,
                window: None,
                opening: false,
                width: 1100.0,
                note: text_editor::Content::new(),
                previous_page: Page::Dashboard,
                cards: [CardMotion::default(); 6],
                brand_hovered: false,
                status: std::array::from_fn(|_| "Stopped".into()),
                logs: VecDeque::new(),
                commands,
                events,
                _tray: tray,
                open_id: open.id().clone(),
                quit_id: quit.id().clone(),
                update_text: "Automatic update checks are enabled by default.".into(),
                update_available: false,
                force_confirmation: false,
            };
            let task = if tray_only { Task::none() } else { app.show() };
            (app, task)
        })?;
    Ok(())
}

impl App {
    fn title(&self, _: window::Id) -> String {
        format!("TrayPilot · {}", env!("CARGO_PKG_VERSION"))
    }
    fn show(&mut self) -> Task<Message> {
        if let Some(id) = self.window {
            return window::gain_focus(id);
        }
        if self.opening {
            return Task::none();
        }
        self.opening = true;
        let (_, task) = window::open(window::Settings {
            size: iced::Size::new(1100.0, 780.0),
            min_size: Some(iced::Size::new(320.0, 400.0)),
            exit_on_close_request: false,
            ..Default::default()
        });
        task.map(Message::WindowOpened)
    }
    fn subscription(&self) -> Subscription<Message> {
        let motion = if self.page == Page::Dashboard
            && self.cards.iter().any(|card| card.started.is_some())
        {
            window::frames().map(Message::Frame)
        } else {
            Subscription::none()
        };
        Subscription::batch([
            motion,
            iced::time::every(Duration::from_millis(500)).map(|_| Message::Tick),
            iced::event::listen_with(|event, _, id| match event {
                iced::Event::Window(window::Event::CloseRequested) => {
                    Some(Message::WindowClose(id))
                }
                iced::Event::Window(window::Event::Resized(size)) => Some(Message::Resized(size)),
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key, modifiers, ..
                }) => shortcut(&key, modifiers),
                _ => None,
            }),
        ])
    }
    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::WindowOpened(id) => {
                self.window = Some(id);
                self.opening = false;
                return window::get_size(id).map(Message::Resized);
            }
            Message::WindowClose(id) => {
                self.window = None;
                self.cards = [CardMotion::default(); 6];
                self.brand_hovered = false;
                return window::close(id);
            }
            Message::Tick => {
                let mut show = false;
                while let Ok(event) = MenuEvent::receiver().try_recv() {
                    if event.id == self.open_id {
                        show = true;
                    }
                    if event.id == self.quit_id {
                        self.send(Command::Quit(false));
                    }
                }
                // A click or double click on the tray icon opens the dashboard.
                while let Ok(event) = tray_icon::TrayIconEvent::receiver().try_recv() {
                    if matches!(event, tray_icon::TrayIconEvent::DoubleClick { .. }) {
                        show = true;
                    }
                }
                while let Ok(event) = self.events.try_recv() {
                    match event {
                        Event::Log(line) => {
                            self.logs.push_back(line);
                            while self.logs.len() > 500 {
                                self.logs.pop_front();
                            }
                        }
                        Event::Status(status) => self.status = status,
                        Event::Saved(config) => {
                            self.config = *config;
                        }
                        Event::Update(message, available) => {
                            self.update_text = message;
                            self.update_available = available;
                        }
                        Event::Exit => return iced::exit(),
                    }
                }
                if show {
                    return self.show();
                }
            }
            Message::Resized(size) => self.width = size.width,
            Message::EditNote(action) => self.note.perform(action),
            Message::HoverBrand(hovered) => self.brand_hovered = hovered,
            Message::HoverCard(index, hovered) => {
                let card = &mut self.cards[index];
                card.origin = card.progress;
                card.target = if hovered { 1.0 } else { 0.0 };
                card.started = Some(Instant::now());
            }
            Message::Frame(now) => {
                for card in &mut self.cards {
                    if let Some(start) = card.started {
                        let fraction =
                            (now.saturating_duration_since(start).as_secs_f32() / 0.2).min(1.0);
                        let eased = 1.0 - (1.0 - fraction).powi(3);
                        card.progress = card.origin + (card.target - card.origin) * eased;
                        if fraction == 1.0 {
                            card.progress = card.target;
                            card.started = None;
                        }
                    }
                }
            }
            Message::Page(page) => {
                if page == Page::Writing && self.page != Page::Writing {
                    self.previous_page = self.page;
                    self.brand_hovered = false;
                }
                if page != Page::Dashboard {
                    self.cards = [CardMotion::default(); 6];
                }
                self.page = page;
            }
            Message::Start(i) => self.send(Command::Start(i)),
            Message::Stop(i) => self.send(Command::Stop(i)),
            Message::StartEnabled => {
                for (i, on) in self.config.startup.into_iter().enumerate() {
                    if on {
                        self.send(Command::Start(i));
                    }
                }
            }
            Message::Save => self.send(Command::Save(Box::new(self.draft.clone()))),
            Message::Toggle(i, on) => self.draft.startup[i] = on,
            Message::SignIn(on) => self.draft.sign_in = on,
            Message::AutoUpdate(on) => self.draft.auto_update = on,
            Message::SkipTls(on) => self.draft.portal_skip_tls_validation = on,
            Message::Field(key, value) => {
                let target = match key.as_str() {
                    "delay" => &mut self.draft.delay_seconds,
                    "portal" => &mut self.draft.portal_url,
                    "pwsh" => &mut self.draft.pwsh,
                    "repository" => &mut self.draft.repository,
                    _ => {
                        let (name, field) = key.split_once('.').unwrap_or(("mysql", "port"));
                        let db = if name == "mysql" {
                            &mut self.draft.mysql
                        } else {
                            &mut self.draft.maria
                        };
                        match field {
                            "exe" => &mut db.executable,
                            "ini" => &mut db.defaults_file,
                            "admin" => &mut db.admin_executable,
                            "user" => &mut db.admin_user,
                            "env" => &mut db.password_env,
                            _ => &mut db.port,
                        }
                    }
                };
                *target = value;
            }
            Message::CheckUpdate => self.send(Command::CheckUpdate),
            Message::InstallUpdate => self.send(Command::InstallUpdate),
            Message::Quit => self.send(Command::Quit(false)),
            Message::ConfirmForce => self.force_confirmation = !self.force_confirmation,
            Message::ForceQuit => self.send(Command::Quit(true)),
            Message::ToggleFocus => {
                let target = focus_target(self.page, self.previous_page);
                return self.update(Message::Page(target));
            }
        }
        Task::none()
    }
    fn view(&self, _: window::Id) -> Element<'_, Message> {
        let wide = self.width >= 960.0;
        let gutter = if wide { 48 } else { 20 };
        let mut nav = row![].spacing(16);
        for (label, page) in [
            ("Dashboard", Page::Dashboard),
            ("Logs", Page::Logs),
            ("Settings", Page::Settings),
            ("Write", Page::Writing),
        ] {
            nav = nav.push(nav_link(label, Message::Page(page), self.page == page));
        }
        let body: Element<'_, Message> = match self.page {
            Page::Dashboard => self.dashboard(wide),
            Page::Logs => {
                let mut lines = column![
                    heading("Activity log"),
                    prose("Latest 500 events. Rotating log files are kept in your local app data.")
                ]
                .spacing(16);
                for line in self.logs.iter().rev() {
                    lines = lines.push(prose(line.as_str()));
                }
                lines.into()
            }
            Page::Settings => self.settings(),
            Page::Writing => column![
                action("Back", Message::Page(self.previous_page), false),
                heading("Writing"),
                prose("Session only. Drafts are cleared when TrayPilot quits."),
                text_editor(&self.note)
                    .placeholder("Begin writing…")
                    .font(READING_FONT)
                    .size(20)
                    .line_height(iced::widget::text::LineHeight::Relative(1.65))
                    .padding(12)
                    .height(Length::Fixed(440.0))
                    .on_action(Message::EditNote)
                    .style(|theme, status| {
                        let mut style = text_editor::default(theme, status);
                        style.background = PAPER.into();
                        style.border = iced::Border::default();
                        style.value = INK;
                        style
                    }),
            ]
            .spacing(16)
            .into(),
        };
        let mut content = column![].spacing(if wide { 64 } else { 36 });
        if self.page != Page::Writing {
            let version_color = if self.brand_hovered {
                MUTED
            } else {
                Color::TRANSPARENT
            };
            let brand = mouse_area(
                row![
                    text("TrayPilot").size(20).color(TITLE),
                    text(concat!("v", env!("CARGO_PKG_VERSION")))
                        .size(13)
                        .color(version_color),
                ]
                .spacing(12)
                .align_y(iced::Alignment::Center),
            )
            .on_enter(Message::HoverBrand(true))
            .on_exit(Message::HoverBrand(false));
            content = content.push(if wide {
                Element::from(
                    row![brand, Space::with_width(Length::Fill), nav]
                        .align_y(iced::Alignment::Center),
                )
            } else {
                column![brand, nav].spacing(12).into()
            });
        }
        content = content.push(body);
        let max_width = if self.page == Page::Dashboard {
            1120
        } else {
            768
        };
        let canvas = container(content.width(Length::Fill))
            .max_width(max_width)
            .padding([if wide { 96 } else { 40 }, gutter]);
        container(scrollable(container(canvas).center_x(Length::Fill)).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_| container::Style::default().background(PAPER).color(INK))
            .into()
    }
    fn dashboard(&self, wide: bool) -> Element<'_, Message> {
        let running = self.status.iter().filter(|s| is_active(s)).count();
        let summary = column![
            text("Dashboard").size(14).color(MUTED),
            row![
                text(running.to_string()).size(56).color(TITLE),
                text(format!("of {} running", self.status.len()))
                    .size(16)
                    .color(MUTED),
            ]
            .spacing(10)
            .align_y(iced::Alignment::End),
        ]
        .spacing(6);
        let cta = action("Start enabled components", Message::StartEnabled, true);
        let content = column![if wide {
            Element::from(
                row![summary, Space::with_width(Length::Fill), cta].align_y(iced::Alignment::End),
            )
        } else {
            column![summary, cta].spacing(20).into()
        }]
        .spacing(28);
        let mut updates = column![
            text("Updates").size(20).color(TITLE),
            prose(&self.update_text),
            action("Check for updates", Message::CheckUpdate, false),
        ]
        .spacing(12);
        if self.update_available {
            updates = updates.push(action("Install and restart", Message::InstallUpdate, true));
        }
        let mut shutdown = column![
            text("Shutdown").size(20).color(TITLE),
            prose("Closing this window keeps TrayPilot running in the tray."),
            action("Quit gracefully", Message::Quit, false),
            styled("Troubleshoot shutdown", Message::ConfirmForce, Kind::Quiet),
        ]
        .spacing(12);
        if self.force_confirmation {
            shutdown = shutdown.push(prose("Force quit abruptly terminates only app-owned database processes and can cause data loss. Use after graceful shutdown fails."))
                .push(styled("Confirm force quit", Message::ForceQuit, Kind::Danger));
        }
        let first = [self.component(0), self.component(1), self.component(2)];
        let second = [
            self.component(3),
            self.card(4, updates),
            self.card(5, shutdown),
        ];
        let mut grid = column![].spacing(16);
        if wide {
            for [first, second, third] in [first, second] {
                grid = grid.push(row![first, second, third].spacing(20));
            }
        } else {
            for item in first.into_iter().chain(second) {
                grid = grid.push(item);
            }
        }
        content.push(grid).into()
    }

    fn component(&self, index: usize) -> Element<'_, Message> {
        let mut controls = row![action(
            if index == 2 { "Log in" } else { "Start" },
            Message::Start(index),
            false,
        )]
        .spacing(8);
        if index != 2 {
            controls = controls.push(styled("Stop", Message::Stop(index), Kind::Quiet));
        }
        let dot = if is_active(&self.status[index]) {
            LIVE_DOT
        } else {
            IDLE_DOT
        };
        let indicator = container(Space::new(10, 10)).style(move |_| container::Style {
            background: Some(dot.into()),
            border: iced::border::rounded(5),
            ..Default::default()
        });
        self.card(
            index,
            column![
                row![
                    text(NAMES[index]).size(20).color(TITLE),
                    Space::with_width(Length::Fill),
                    indicator
                ]
                .align_y(iced::Alignment::Center),
                prose(&self.status[index]),
                controls
            ]
            .spacing(12),
        )
    }

    fn card<'a>(
        &self,
        index: usize,
        body: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        let progress = self.cards[index].progress;
        let lift = 4.0 * progress;
        let surface = container(body)
            .width(Length::Fill)
            .padding(24)
            .style(move |_| container::Style {
                background: Some(Color::WHITE.into()),
                border: iced::border::rounded(18),
                // Flat at rest (hairline shadow), shadow-2xl when lifted.
                shadow: iced::Shadow {
                    color: Color::from_rgba(0.06, 0.09, 0.165, 0.05 + 0.15 * progress),
                    offset: iced::Vector::new(0.0, 1.0 + 19.0 * progress),
                    blur_radius: 2.0 + 48.0 * progress,
                },
                ..Default::default()
            });
        mouse_area(column![
            Space::with_height(4.0 - lift),
            surface,
            Space::with_height(lift),
        ])
        .on_enter(Message::HoverCard(index, true))
        .on_exit(Message::HoverCard(index, false))
        .into()
    }
    fn settings(&self) -> Element<'_, Message> {
        let field = |label: &'static str, key: String, value: &str| -> Element<'_, Message> {
            column![
                text(label).size(13),
                text_input(label, value)
                    .on_input(move |v| Message::Field(key.clone(), v))
                    .padding(12)
                    .style(|theme, status| {
                        let mut style = text_input::default(theme, status);
                        style.background = match status {
                            text_input::Status::Focused => Color::from_rgb(0.91, 0.94, 0.98),
                            _ => Color::WHITE,
                        }
                        .into();
                        style.border = iced::border::rounded(6);
                        style.value = INK;
                        style
                    })
            ]
            .spacing(8)
            .into()
        };
        let mut settings = column![
            row![heading("Settings"), Space::with_width(Length::Fill), action("Save settings", Message::Save, true)]
                .align_y(iced::Alignment::Center),
            prose("Save applies to future starts. Stop a running component before changing its paths or port."),
            checkbox("Start app at Windows sign-in", self.draft.sign_in).on_toggle(Message::SignIn),
            field("Sign-in delay (seconds)", "delay".into(), &self.draft.delay_seconds),
            section("Automatically run at sign-in")].spacing(16);
        for (i, name) in NAMES.into_iter().enumerate() {
            settings = settings.push(
                checkbox(name, self.draft.startup[i]).on_toggle(move |on| Message::Toggle(i, on)),
            );
        }
        for (name, label, db) in [
            ("mysql", "MySQL", &self.draft.mysql),
            ("maria", "MariaDB", &self.draft.maria),
        ] {
            settings = settings.push(section(label));
            for (label, suffix, value) in [
                ("Server executable", "exe", &db.executable),
                ("Defaults file (my.ini)", "ini", &db.defaults_file),
                (
                    "Admin executable (mysqladmin.exe)",
                    "admin",
                    &db.admin_executable,
                ),
                ("Port", "port", &db.port),
                ("Shutdown admin user", "user", &db.admin_user),
                (
                    "Shutdown password environment variable",
                    "env",
                    &db.password_env,
                ),
            ] {
                settings = settings.push(field(label, format!("{name}.{suffix}"), value));
            }
        }
        settings = settings.push(section("Sophos"))
            .push(field("Portal URL", "portal".into(), &self.draft.portal_url))
            .push(prose("Uses PORTAL_USER and PORTAL_PASS from your Windows environment. Restart the app after changing them."))
            .push(checkbox("Allow self-signed portal certificates (matches existing script)", self.draft.portal_skip_tls_validation).on_toggle(Message::SkipTls))
            .push(section("PowerShell helper"))
            .push(field("PowerShell 7 executable", "pwsh".into(), &self.draft.pwsh))
            .push(section("Release updates"))
            .push(field("Public GitHub repository (owner/repository)", "repository".into(), &self.draft.repository))
            .push(checkbox("Automatically check, install, and restart for updates", self.draft.auto_update).on_toggle(Message::AutoUpdate))
            .push(prose("Updates preserve running components. Automatic checks run after 30 seconds, then every 6 hours. Signed release configuration is required."))
            .push(action("Save settings", Message::Save, true));
        settings.into()
    }
}

// Bento palette: one blue accent (#1D4ED8, 6.7:1 on white), slate text.
const PAPER: Color = Color::from_rgb(0.957, 0.965, 0.976); // #F4F6F9
const INK: Color = Color::from_rgb(0.20, 0.255, 0.333); // #334155 slate-700
const TITLE: Color = Color::from_rgb(0.059, 0.09, 0.165); // #0F172A slate-900
const MUTED: Color = Color::from_rgb(0.278, 0.333, 0.412); // #475569 slate-600, AA on PAPER
const BLUE: Color = Color::from_rgb(0.114, 0.306, 0.847); // #1D4ED8 accent
const BLUE_DEEP: Color = Color::from_rgb(0.118, 0.251, 0.686); // #1E40AF primary hover
const BLUE_SOFT: Color = Color::from_rgb(0.91, 0.933, 0.988); // hover wash
const DANGER: Color = Color::from_rgb(0.725, 0.11, 0.11); // #B91C1C, 6.5:1 on DANGER_SOFT
const DANGER_SOFT: Color = Color::from_rgb(0.996, 0.949, 0.949); // #FEF2F2
const IDLE_DOT: Color = Color::from_rgb(0.796, 0.835, 0.882); // #CBD5E1
const LIVE_DOT: Color = Color::from_rgb(0.086, 0.639, 0.29); // #16A34A
const READING_FONT: Font = Font::with_name("Georgia");

/// True when an engine status string means the component is up.
fn is_active(status: &str) -> bool {
    status.starts_with("Running")
        || status.starts_with("Logged in")
        || status.starts_with("Started")
}

/// (background, text) for a button kind. Quiet actions stay fully opaque so they
/// keep AA contrast; Iced 0.13 buttons take no keyboard focus, so hiding them would strand keyboard users.
fn button_colors(kind: Kind, hovered: bool) -> (Option<Color>, Color) {
    match (kind, hovered) {
        (Kind::Primary, false) => (Some(BLUE), Color::WHITE),
        (Kind::Primary, true) => (Some(BLUE_DEEP), Color::WHITE),
        (Kind::Link, false) => (None, BLUE),
        (Kind::Quiet, false) => (None, MUTED),
        (Kind::Link | Kind::Quiet, true) => (Some(BLUE_SOFT), BLUE),
        (Kind::Danger, false) => (Some(DANGER_SOFT), DANGER),
        (Kind::Danger, true) => (Some(DANGER), Color::WHITE),
    }
}

/// Page that the focus toggle switches to: Write, or back to where the user came from.
fn focus_target(page: Page, previous: Page) -> Page {
    if page == Page::Writing {
        previous
    } else {
        Page::Writing
    }
}

/// Keyboard shortcuts: Ctrl+1..4 switch pages, Ctrl+Shift+F toggles focus (Write) mode.
fn shortcut(key: &iced::keyboard::Key, modifiers: iced::keyboard::Modifiers) -> Option<Message> {
    use iced::keyboard::Key;
    let Key::Character(c) = key else { return None };
    if !modifiers.command() {
        return None;
    }
    match (c.as_str(), modifiers.shift()) {
        ("f" | "F", true) => Some(Message::ToggleFocus),
        ("1", false) => Some(Message::Page(Page::Dashboard)),
        ("2", false) => Some(Message::Page(Page::Logs)),
        ("3", false) => Some(Message::Page(Page::Settings)),
        ("4", false) => Some(Message::Page(Page::Writing)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_statuses() {
        assert!(is_active("Running (PID 42)"));
        assert!(is_active("Logged in (portal returned LIVE)"));
        assert!(is_active("Started; readiness timed out"));
        for idle in [
            "Stopped",
            "Failed",
            "Exited",
            "Port already in use (not managed)",
        ] {
            assert!(!is_active(idle), "{idle}");
        }
    }

    #[test]
    fn quiet_and_danger_buttons_are_not_primary() {
        assert_eq!(button_colors(Kind::Quiet, false), (None, MUTED));
        assert_eq!(button_colors(Kind::Danger, false).1, DANGER);
        assert_ne!(button_colors(Kind::Danger, false).0, Some(BLUE));
    }

    #[test]
    fn shortcuts() {
        use iced::keyboard::{Key, Modifiers};
        let key = |s: &str| Key::Character(s.into());
        assert!(matches!(
            shortcut(&key("2"), Modifiers::CTRL),
            Some(Message::Page(Page::Logs))
        ));
        assert!(matches!(
            shortcut(&key("F"), Modifiers::CTRL | Modifiers::SHIFT),
            Some(Message::ToggleFocus)
        ));
        assert!(shortcut(&key("2"), Modifiers::empty()).is_none());
        assert!(shortcut(&key("9"), Modifiers::CTRL).is_none());
    }

    #[test]
    fn focus_toggle_returns_to_previous_page() {
        assert_eq!(focus_target(Page::Logs, Page::Dashboard), Page::Writing);
        assert_eq!(focus_target(Page::Writing, Page::Logs), Page::Logs);
    }
}

#[derive(Clone, Copy, Default)]
struct CardMotion {
    progress: f32,
    origin: f32,
    target: f32,
    started: Option<Instant>,
}

fn heading(label: &'static str) -> iced::widget::Text<'static> {
    text(label).size(40).color(TITLE)
}

fn prose(value: &str) -> iced::widget::Text<'_> {
    text(value)
        .font(READING_FONT)
        .size(16)
        .color(INK)
        .line_height(iced::widget::text::LineHeight::Relative(1.65))
}

fn section(label: &'static str) -> Element<'static, Message> {
    container(text(label).size(20).color(TITLE))
        .padding([16, 0])
        .into()
}

/// Top-nav link: plain text, accent colour when active.
fn nav_link<'a>(
    label: &'static str,
    message: Message,
    active: bool,
) -> button::Button<'a, Message> {
    // Active page differs by weight too, not colour alone.
    let weight = if active {
        iced::font::Weight::Medium
    } else {
        iced::font::Weight::Normal
    };
    button(text(label).size(14).font(Font {
        weight,
        ..Font::with_name("Inter")
    }))
    .padding([8, 4])
    .on_press(message)
    .style(move |_, status| button::Style {
        text_color: if active || status == button::Status::Hovered {
            BLUE
        } else {
            MUTED
        },
        ..Default::default()
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Filled accent; one per screen.
    Primary,
    /// Accent text link.
    Link,
    /// Secondary card action: slate text, accent on hover.
    Quiet,
    /// Destructive confirmation: red text on a red wash.
    Danger,
}

fn action<'a>(
    label: &'static str,
    message: Message,
    emphasized: bool,
) -> button::Button<'a, Message> {
    styled(
        label,
        message,
        if emphasized {
            Kind::Primary
        } else {
            Kind::Link
        },
    )
}

fn styled<'a>(label: &'static str, message: Message, kind: Kind) -> button::Button<'a, Message> {
    button(text(label).size(14))
        .padding([8, 12])
        .on_press(message)
        .style(move |_, status| {
            let hovered = status == button::Status::Hovered;
            let (background, text_color) = button_colors(kind, hovered);
            button::Style {
                background: background.map(Into::into),
                text_color,
                border: iced::border::rounded(10),
                shadow: if hovered {
                    iced::Shadow {
                        color: Color::from_rgba(0.14, 0.20, 0.30, 0.18),
                        offset: iced::Vector::new(0.0, 4.0),
                        blur_radius: 18.0,
                    }
                } else {
                    iced::Shadow::default()
                },
            }
        })
}
