#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod engine;
mod platform;
mod updater;

use config::Config;
use engine::{is_active, is_starting, Command, Event, NAMES};
use iced::{
    widget::{
        button, checkbox, column, container, radio, row, scrollable, text, text_input, Space,
    },
    window, Alignment, Color, Element, Font, Length, Subscription, Task, Theme,
};
use std::{
    collections::VecDeque,
    sync::mpsc::{Receiver, Sender},
    time::Duration,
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
}

/// Dashboard keyboard actions, handled only while the Dashboard is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Key {
    Find,
    Up,
    Down,
    Enter { shift: bool },
    Escape,
}

#[derive(Debug, Clone)]
enum Message {
    Tick,
    WindowOpened(window::Id),
    WindowClose(window::Id),
    Resized(iced::Size),
    Page(Page),
    Key(Key),
    Filter(String),
    Start(usize),
    Stop(usize),
    StartEnabled,
    Save,
    Field(String, String),
    Toggle(usize, bool),
    SignIn(bool),
    AutoUpdate(bool),
    SkipTls(bool),
    Mode(&'static str),
    Accent(&'static str),
    CheckUpdate,
    InstallUpdate,
    Quit,
    ConfirmForce,
    ForceQuit,
}

struct App {
    config: Config,
    draft: Config,
    page: Page,
    window: Option<window::Id>,
    opening: bool,
    width: f32,
    system_dark: bool,
    filter: String,
    /// Index into `visible_rows(..)`; always clamped to the rows currently shown.
    highlight: Option<usize>,
    status: [String; 4],
    since: [Option<String>; 4],
    logs: VecDeque<String>,
    commands: Sender<Command>,
    events: Receiver<Event>,
    _tray: TrayIcon,
    open_id: tray_icon::menu::MenuId,
    quit_id: tray_icon::menu::MenuId,
    update_text: String,
    update_available: bool,
    force_confirmation: bool,
    /// Result of the last Save: (message, succeeded).
    save_note: Option<(String, bool)>,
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
        .theme(App::theme)
        .run_with(move || {
            let mut app = App {
                draft: config.clone(),
                config,
                page: Page::Dashboard,
                window: None,
                opening: false,
                width: 900.0,
                system_dark: platform::system_dark(),
                filter: String::new(),
                highlight: None,
                status: std::array::from_fn(|_| "Stopped".into()),
                since: Default::default(),
                logs: VecDeque::new(),
                commands,
                events,
                _tray: tray,
                open_id: open.id().clone(),
                quit_id: quit.id().clone(),
                update_text: "Automatic update checks are enabled by default.".into(),
                update_available: false,
                force_confirmation: false,
                save_note: None,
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
    fn palette(&self) -> Palette {
        palette(&self.draft.mode, &self.draft.accent, self.system_dark)
    }
    fn theme(&self, _: window::Id) -> Theme {
        if self.palette().dark {
            Theme::Dark
        } else {
            Theme::Light
        }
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
            size: iced::Size::new(900.0, 620.0),
            min_size: Some(iced::Size::new(320.0, 400.0)),
            exit_on_close_request: false,
            ..Default::default()
        });
        task.map(Message::WindowOpened)
    }
    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            iced::time::every(Duration::from_millis(500)).map(|_| Message::Tick),
            iced::event::listen_with(|event, status, id| match event {
                iced::Event::Window(window::Event::CloseRequested) => {
                    Some(Message::WindowClose(id))
                }
                iced::Event::Window(window::Event::Resized(size)) => Some(Message::Resized(size)),
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key, modifiers, ..
                }) => shortcut(&key, modifiers, status == iced::event::Status::Captured),
                _ => None,
            }),
        ])
    }
    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
    fn rows(&self) -> Vec<Row> {
        visible_rows(&self.filter, self.force_confirmation)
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
                return window::close(id);
            }
            Message::Tick => {
                self.system_dark = platform::system_dark();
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
                        Event::Status(status, since) => {
                            self.status = status;
                            self.since = since;
                        }
                        Event::Saved(config) => {
                            self.config = *config;
                            self.save_note =
                                Some(("Settings saved. They apply to future starts.".into(), true));
                        }
                        Event::SaveFailed(error) => {
                            self.save_note = Some((format!("Not saved: {error}"), false));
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
            Message::Page(page) => self.page = page,
            Message::Filter(value) => {
                self.filter = value;
                let len = self.rows().len();
                // Typing highlights the top match, so filter + Enter runs it.
                let wanted = if self.filter.trim().is_empty() {
                    self.highlight
                } else {
                    Some(0)
                };
                self.highlight = clamp_highlight(wanted, len);
            }
            Message::Key(key) if self.page == Page::Dashboard => {
                let rows = self.rows();
                match key {
                    Key::Find => return text_input::focus(filter_id()),
                    Key::Up | Key::Down => {
                        if !rows.is_empty() {
                            let last = rows.len() - 1;
                            self.highlight = Some(match (self.highlight, key) {
                                (None, Key::Down) => 0,
                                (None, _) => last,
                                (Some(i), Key::Down) => (i + 1).min(last),
                                (Some(i), _) => i.saturating_sub(1),
                            });
                        }
                    }
                    Key::Enter { shift } => {
                        let row = self.highlight.and_then(|i| rows.get(i).copied());
                        if let Some((_, Some(message), _)) =
                            row.and_then(|r| self.buttons(r).into_iter().nth(shift as usize))
                        {
                            return self.update(message);
                        }
                    }
                    Key::Escape => {
                        if self.filter.is_empty() {
                            self.highlight = None;
                        } else {
                            self.filter.clear();
                            self.highlight = clamp_highlight(self.highlight, self.rows().len());
                        }
                    }
                }
            }
            Message::Key(_) => {}
            Message::Start(i) => self.send(Command::Start(i)),
            Message::Stop(i) => self.send(Command::Stop(i)),
            Message::StartEnabled => {
                for (i, on) in self.config.startup.into_iter().enumerate() {
                    if on {
                        self.send(Command::Start(i));
                    }
                }
            }
            Message::Save => {
                self.save_note = Some(("Saving…".into(), true));
                self.send(Command::Save(Box::new(self.draft.clone())));
            }
            Message::Toggle(i, on) => self.draft.startup[i] = on,
            Message::SignIn(on) => self.draft.sign_in = on,
            Message::AutoUpdate(on) => self.draft.auto_update = on,
            Message::SkipTls(on) => self.draft.portal_skip_tls_validation = on,
            Message::Mode(mode) => self.draft.mode = mode.into(),
            Message::Accent(accent) => self.draft.accent = accent.into(),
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
            Message::ConfirmForce => {
                self.force_confirmation = !self.force_confirmation;
                let rows = self.rows();
                // Opening the panel moves the highlight onto it so Force quit is keyboard-reachable.
                self.highlight = if self.force_confirmation {
                    rows.iter().position(|r| *r == Row::Force)
                } else {
                    clamp_highlight(self.highlight, rows.len())
                };
            }
            Message::ForceQuit => self.send(Command::Quit(true)),
        }
        Task::none()
    }

    /// (label, message when enabled, kind). First is the Enter action, second Shift+Enter.
    fn buttons(&self, row: Row) -> Vec<(&'static str, Option<Message>, Kind)> {
        match row {
            Row::Component(i) => {
                let active = is_active(&self.status[i]) || is_starting(&self.status[i]);
                // Sophos login can always be retried.
                let start = (i == 2 || !active).then_some(Message::Start(i));
                let mut b = vec![(if i == 2 { "Log in" } else { "Start" }, start, Kind::Normal)];
                if i != 2 {
                    b.push(("Stop", active.then_some(Message::Stop(i)), Kind::Normal));
                }
                b
            }
            Row::Updates => {
                let mut b = vec![("Check", Some(Message::CheckUpdate), Kind::Normal)];
                if self.update_available {
                    b.push((
                        "Install and restart",
                        Some(Message::InstallUpdate),
                        Kind::Primary,
                    ));
                }
                b
            }
            Row::Quit => vec![
                ("Quit", Some(Message::Quit), Kind::Normal),
                ("Failed?", Some(Message::ConfirmForce), Kind::Normal),
            ],
            Row::Force => vec![("Force quit", Some(Message::ForceQuit), Kind::Danger)],
        }
    }

    fn view(&self, _: window::Id) -> Element<'_, Message> {
        let p = self.palette();
        let running = self.status.iter().filter(|s| is_active(s)).count();
        let mut nav = row![].spacing(6).align_y(Alignment::Center);
        for (label, key, page) in [
            ("Home", "Ctrl 1", Page::Dashboard),
            ("Log", "2", Page::Logs),
            ("Settings", "3", Page::Settings),
        ] {
            nav = nav.push(nav_button(p, label, key, page, self.page == page));
        }
        let header = container(
            row![
                text("TrayPilot")
                    .size(16)
                    .font(weight(iced::font::Weight::Semibold)),
                text(format!("{running}/{} running", self.status.len()))
                    .size(13)
                    .color(p.muted),
                btn(
                    p,
                    "Start enabled",
                    Some(Message::StartEnabled),
                    Kind::Primary
                ),
                Space::with_width(Length::Fill),
                nav,
            ]
            .spacing(14)
            .align_y(Alignment::Center),
        )
        .padding([12, 20]);
        let body = match self.page {
            Page::Dashboard => self.dashboard(p),
            Page::Logs => self.logs_page(p),
            Page::Settings => self.settings(p),
        };
        container(column![
            header,
            rule(p),
            scrollable(container(body).padding([14, 20])).height(Length::Fill),
        ])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            text_color: Some(p.ink),
            background: Some(p.bg.into()),
            ..Default::default()
        })
        .into()
    }

    fn dashboard(&self, p: Palette) -> Element<'_, Message> {
        let filter = text_input(
            "Type to filter   ·   Ctrl K or /   ·   ↑ ↓ Enter",
            &self.filter,
        )
        .id(filter_id())
        .on_input(Message::Filter)
        .padding([8, 14])
        .size(15)
        .style(move |_, status| input_style(p, status));
        let rows = self.rows();
        let mut components = Vec::new();
        let mut actions = Vec::new();
        for (index, &row) in rows.iter().enumerate() {
            let view = self.row_view(p, row, self.highlight == Some(index));
            match row {
                Row::Component(_) => components.push(view),
                _ => actions.push(view),
            }
        }
        let mut left = column![].spacing(6);
        for (label, items) in [("Components", components), ("Actions", actions)] {
            if !items.is_empty() {
                left = left
                    .push(text(label).size(12).color(p.muted))
                    .push(list(p, items));
            }
        }
        let mut activity = column![text("Latest activity").size(12).color(p.muted)].spacing(8);
        for line in self.logs.iter().rev().take(7) {
            let (stamp, message) = split_log(line);
            activity = activity.push(
                row![
                    text(stamp.get(11..).unwrap_or(stamp))
                        .size(12)
                        .color(p.muted),
                    text(message).size(13),
                ]
                .spacing(6),
            );
        }
        let panel = container(activity)
            .width(Length::Fixed(280.0))
            .padding(14)
            .style(move |_| card(p));
        let grid: Element<'_, Message> = if self.width >= 760.0 {
            row![left.width(Length::Fill), panel].spacing(18).into()
        } else {
            column![left, panel].spacing(18).into()
        };
        column![filter, grid].spacing(10).into()
    }

    fn row_view(&self, p: Palette, row: Row, highlighted: bool) -> Element<'_, Message> {
        let (meta, detail) = match row {
            Row::Component(i) => {
                let port = match i {
                    0 => format!(":{}", self.config.mysql.port),
                    1 => format!(":{}", self.config.maria.port),
                    _ => String::new(),
                };
                let status = &self.status[i];
                let detail = match &self.since[i] {
                    Some(t) => format!("Since {t} · {status}"),
                    None => status.clone(),
                };
                (port, detail)
            }
            Row::Updates => (String::new(), self.update_text.clone()),
            Row::Quit => (
                String::new(),
                "Stops the helper and app-owned databases.".into(),
            ),
            Row::Force => (
                String::new(),
                "Abruptly terminates only app-owned database processes and can cause data loss. \
                 Use after graceful shutdown fails."
                    .into(),
            ),
        };
        let dot_color = match row {
            Row::Component(i) if is_active(&self.status[i]) => Some(p.live),
            Row::Component(_) => Some(p.idle),
            _ => None,
        };
        let dot = container(Space::new(8, 8)).style(move |_| container::Style {
            background: dot_color.map(Into::into),
            border: iced::border::rounded(4),
            ..Default::default()
        });
        let buttons = self.buttons(row);
        let mut right = row![].spacing(6).align_y(Alignment::Center);
        if highlighted {
            let mut hint = row![
                keycap(p, "Enter"),
                text(buttons[0].0.to_lowercase()).size(12).color(p.muted)
            ]
            .spacing(4)
            .align_y(Alignment::Center);
            if let Some((label, ..)) = buttons.get(1) {
                hint = hint
                    .push(Space::with_width(6))
                    .push(keycap(p, "Shift Enter"))
                    .push(text(label.to_lowercase()).size(12).color(p.muted));
            }
            right = right.push(hint).push(Space::with_width(6));
        }
        for (label, message, kind) in buttons {
            right = right.push(btn(p, label, message, kind));
        }
        let body = row![
            dot,
            column![
                row![
                    text(row.title()).font(weight(iced::font::Weight::Semibold)),
                    text(meta).size(12).color(p.muted),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                text(detail).size(12).color(p.muted),
            ]
            .width(Length::Fill),
            right,
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let tint = if row == Row::Force {
            Some(mix(p.danger, p.surface, 0.1))
        } else if highlighted {
            Some(mix(p.accent, p.surface, 0.1))
        } else {
            None
        };
        // Fixed height: Length::Fill inside the page scrollable panics in Iced 0.13.
        let bar = container(Space::new(3, 36)).style(move |_| container::Style {
            background: highlighted.then_some(p.accent.into()),
            ..Default::default()
        });
        container(
            row![bar, container(body).padding([9, 11]).width(Length::Fill)]
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: tint.map(Into::into),
            ..Default::default()
        })
        .into()
    }

    fn logs_page(&self, p: Palette) -> Element<'_, Message> {
        let mut lines = Vec::new();
        for line in self.logs.iter().rev() {
            let (stamp, message) = split_log(line);
            lines.push(
                container(
                    row![
                        text(stamp)
                            .size(12)
                            .color(p.muted)
                            .width(Length::Fixed(140.0)),
                        text(message).size(13),
                    ]
                    .spacing(10),
                )
                .padding([8, 14])
                .into(),
            );
        }
        let mut page = column![
            title("Log"),
            text("Latest 500 events this session. Rotating log files are kept in your local app data.")
                .color(p.muted),
        ]
        .spacing(4);
        if !lines.is_empty() {
            page = page.push(Space::with_height(10)).push(list(p, lines));
        }
        page.into()
    }

    fn settings(&self, p: Palette) -> Element<'_, Message> {
        let field = |label: &'static str, key: String, value: &str| -> Element<'_, Message> {
            row![
                text(label).size(13).width(Length::Fixed(240.0)),
                text_input(label, value)
                    .on_input(move |v| Message::Field(key.clone(), v))
                    .size(13)
                    .padding([6, 8])
                    .style(move |_, status| input_style(p, status)),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
        };
        let check =
            |label: String, on: bool, f: Box<dyn Fn(bool) -> Message>| -> Element<'_, Message> {
                checkbox(label, on)
                    .on_toggle(f)
                    .size(16)
                    .text_size(13)
                    .style(move |_, status| checkbox_style(p, status))
                    .into()
            };
        let note = |value: &'static str| -> Element<'_, Message> {
            text(value).size(12).color(p.muted).into()
        };

        let mode = MODES
            .iter()
            .find(|(v, _)| *v == self.draft.mode)
            .map(|(v, _)| *v);
        let accent = ACCENTS
            .iter()
            .find(|(v, ..)| *v == self.draft.accent)
            .map(|(v, ..)| *v);
        let mut modes = row![].spacing(14);
        for (value, label) in MODES {
            modes = modes.push(
                radio(label, value, mode, Message::Mode)
                    .size(14)
                    .text_size(13)
                    .style(move |_, s| radio_style(p, s)),
            );
        }
        let mut accents = row![].spacing(14);
        for (value, label, light, dark) in ACCENTS {
            let swatch = hex(if p.dark { dark } else { light });
            accents = accents.push(
                row![
                    radio("", value, accent, Message::Accent)
                        .size(14)
                        .spacing(0)
                        .style(move |_, s| radio_style(p, s)),
                    container(Space::new(12, 12)).style(move |_| container::Style {
                        background: Some(swatch.into()),
                        border: iced::border::rounded(3),
                        ..Default::default()
                    }),
                    text(label).size(13),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        let labeled =
            |label: &'static str, content: Element<'static, Message>| -> Element<'_, Message> {
                row![text(label).size(13).width(Length::Fixed(240.0)), content]
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .into()
            };

        let mut startup = vec![
            check(
                "Start app at Windows sign-in".into(),
                self.draft.sign_in,
                Box::new(Message::SignIn),
            ),
            field(
                "Sign-in delay (seconds)",
                "delay".into(),
                &self.draft.delay_seconds,
            ),
        ];
        for (i, name) in NAMES.into_iter().enumerate() {
            startup.push(check(
                format!("Run {name} at sign-in"),
                self.draft.startup[i],
                Box::new(move |on| Message::Toggle(i, on)),
            ));
        }
        // Shown at the top and bottom so Save is reachable without scrolling back up.
        let save_bar = || -> Element<'_, Message> {
            let mut bar = row![].spacing(10).align_y(Alignment::Center);
            if let Some((note, ok)) = &self.save_note {
                bar = bar.push(
                    text(note)
                        .size(13)
                        .color(if *ok { p.live } else { p.danger }),
                );
            }
            bar.push(btn(p, "Save settings", Some(Message::Save), Kind::Primary))
                .into()
        };
        let mut groups = column![
            row![
                column![
                    title("Settings"),
                    text("Save applies to future starts. Stop a running component before changing its paths or port.")
                        .color(p.muted),
                ]
                .spacing(4)
                .width(Length::Fill),
                save_bar(),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            group(p, "Appearance", vec![labeled("Mode", modes.into()), labeled("Accent", accents.into())]),
            group(p, "Startup", startup),
        ]
        .spacing(12);
        for (name, label, db) in [
            ("mysql", "MySQL", &self.draft.mysql),
            ("maria", "MariaDB", &self.draft.maria),
        ] {
            let mut items = Vec::new();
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
                items.push(field(label, format!("{name}.{suffix}"), value));
            }
            groups = groups.push(group(p, label, items));
        }
        groups
            .push(group(p, "Sophos", vec![
                field("Portal URL", "portal".into(), &self.draft.portal_url),
                note("Uses PORTAL_USER and PORTAL_PASS from your Windows environment. Restart the app after changing them."),
                check("Allow self-signed portal certificates (matches existing script)".into(), self.draft.portal_skip_tls_validation, Box::new(Message::SkipTls)),
            ]))
            .push(group(p, "PowerShell helper", vec![
                field("PowerShell 7 executable", "pwsh".into(), &self.draft.pwsh),
            ]))
            .push(group(p, "Release updates", vec![
                field("Public GitHub repository (owner/repository)", "repository".into(), &self.draft.repository),
                check("Automatically check, install, and restart for updates".into(), self.draft.auto_update, Box::new(Message::AutoUpdate)),
                note("Updates preserve running components. Automatic checks run after 30 seconds, then every 6 hours. Signed release configuration is required."),
            ]))
            .push(container(save_bar()).align_right(Length::Fill))
            .into()
    }
}

/// Dashboard rows, in display order.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    Component(usize),
    Updates,
    Quit,
    /// Force-quit confirmation; only present while the panel is open.
    Force,
}

impl Row {
    fn title(self) -> &'static str {
        match self {
            Row::Component(i) => NAMES[i],
            Row::Updates => "Check for updates",
            Row::Quit => "Quit gracefully",
            Row::Force => "Force quit",
        }
    }
}

/// Rows whose title contains the filter (case-insensitive). The force panel follows the Quit row.
fn visible_rows(filter: &str, force_open: bool) -> Vec<Row> {
    let query = filter.trim().to_lowercase();
    let mut rows: Vec<Row> = (0..NAMES.len())
        .map(Row::Component)
        .chain([Row::Updates, Row::Quit])
        .filter(|r| r.title().to_lowercase().contains(&query))
        .collect();
    if force_open && rows.contains(&Row::Quit) {
        rows.push(Row::Force);
    }
    rows
}

fn clamp_highlight(highlight: Option<usize>, len: usize) -> Option<usize> {
    highlight.filter(|_| len > 0).map(|i| i.min(len - 1))
}

/// Engine log lines are "YYYY-MM-DD HH:MM:SS  message".
fn split_log(line: &str) -> (&str, &str) {
    line.split_once("  ").unwrap_or(("", line))
}

fn filter_id() -> text_input::Id {
    text_input::Id::new("filter")
}

/// Ctrl+1–3 switch pages; Ctrl+K or `/` find; arrows, Enter, Esc drive the dashboard list.
fn shortcut(
    key: &iced::keyboard::Key,
    modifiers: iced::keyboard::Modifiers,
    captured: bool,
) -> Option<Message> {
    use iced::keyboard::{key::Named, Key as K};
    match key {
        K::Named(Named::ArrowUp) => Some(Message::Key(Key::Up)),
        K::Named(Named::ArrowDown) => Some(Message::Key(Key::Down)),
        K::Named(Named::Enter) => Some(Message::Key(Key::Enter {
            shift: modifiers.shift(),
        })),
        K::Named(Named::Escape) => Some(Message::Key(Key::Escape)),
        K::Character(c) if modifiers.command() => match c.as_str() {
            "1" => Some(Message::Page(Page::Dashboard)),
            "2" => Some(Message::Page(Page::Logs)),
            "3" => Some(Message::Page(Page::Settings)),
            "k" | "K" => Some(Message::Key(Key::Find)),
            _ => None,
        },
        // `/` typed into a text field stays text.
        K::Character(c) if c.as_str() == "/" && !captured => Some(Message::Key(Key::Find)),
        _ => None,
    }
}

// ---- Theme ----

const MODES: [(&str, &str); 3] = [
    ("light", "Light"),
    ("dark", "Dark"),
    ("system", "Match Windows"),
];

/// (config value, label, light accent, dark accent). Ochre light is darkened from #B7791F for 4.5:1.
const ACCENTS: [(&str, &str, u32, u32); 5] = [
    ("oxide", "Oxide", 0xC2410C, 0xFB923C),
    ("teal", "Teal", 0x0F766E, 0x2DD4BF),
    ("ochre", "Ochre", 0x975A16, 0xE8A93E),
    ("indigo", "Indigo", 0x4338CA, 0xA5B4FC),
    ("green", "Green", 0x14532D, 0x86EFAC),
];

#[derive(Debug, Clone, Copy, PartialEq)]
struct Palette {
    dark: bool,
    bg: Color,
    surface: Color,
    line: Color,
    ink: Color,
    muted: Color,
    accent: Color,
    /// Text on an accent fill.
    accent_ink: Color,
    live: Color,
    idle: Color,
    danger: Color,
    key: Color,
}

/// Unknown mode means "system"; unknown accent means Oxide.
fn palette(mode: &str, accent: &str, system_dark: bool) -> Palette {
    let dark = match mode {
        "dark" => true,
        "light" => false,
        _ => system_dark,
    };
    let (_, _, light, night) = ACCENTS
        .into_iter()
        .find(|(v, ..)| *v == accent)
        .unwrap_or(ACCENTS[0]);
    let pick = |l: u32, d: u32| hex(if dark { d } else { l });
    Palette {
        dark,
        bg: pick(0xF5F6F8, 0x1A1C21),
        surface: pick(0xFFFFFF, 0x22252B),
        line: pick(0xE1E4E9, 0x33373F),
        ink: pick(0x1D2026, 0xE7E9ED),
        muted: pick(0x5C6370, 0x9BA2AE),
        accent: pick(light, night),
        accent_ink: pick(0xFFFFFF, 0x1A1C21),
        live: pick(0x15803D, 0x4ADE80),
        idle: pick(0xB6BCC6, 0x4D535D),
        danger: pick(0xB91C1C, 0xFCA5A5),
        key: pick(0xEEF0F3, 0x2C3037),
    }
}

fn hex(v: u32) -> Color {
    Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// `amount` of `a` over `b`.
fn mix(a: Color, b: Color, amount: f32) -> Color {
    let m = |x: f32, y: f32| x * amount + y * (1.0 - amount);
    Color::from_rgb(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b))
}

fn weight(weight: iced::font::Weight) -> Font {
    Font {
        weight,
        ..Font::with_name("Inter")
    }
}

fn card(p: Palette) -> container::Style {
    container::Style {
        background: Some(p.surface.into()),
        border: iced::Border {
            color: p.line,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..Default::default()
    }
}

fn rule<'a>(p: Palette) -> Element<'a, Message> {
    container(Space::new(Length::Fill, 1))
        .style(move |_| container::Style {
            background: Some(p.line.into()),
            ..Default::default()
        })
        .into()
}

fn title(label: &'static str) -> iced::widget::Text<'static> {
    text(label)
        .size(20)
        .font(weight(iced::font::Weight::Semibold))
}

/// Bordered card with a hairline between items.
fn list<'a>(p: Palette, items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let mut body = column![];
    for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            body = body.push(rule(p));
        }
        body = body.push(item);
    }
    container(body)
        .width(Length::Fill)
        .style(move |_| card(p))
        .into()
}

/// Settings group: muted title, then padded items in a bordered card.
fn group<'a>(
    p: Palette,
    label: &'static str,
    items: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut rows = vec![container(text(label).size(12).color(p.muted))
        .padding([8, 14])
        .into()];
    rows.extend(
        items
            .into_iter()
            .map(|item| container(item).padding([9, 14]).into()),
    );
    list(p, rows)
}

fn keycap<'a>(p: Palette, label: &'static str) -> Element<'a, Message> {
    container(text(label).size(12).color(p.muted))
        .padding([0, 5])
        .style(move |_| container::Style {
            background: Some(p.key.into()),
            border: iced::Border {
                color: p.line,
                width: 1.0,
                radius: 4.0.into(),
            },
            // Stands in for the mockup's 2px bottom border.
            shadow: iced::Shadow {
                color: p.line,
                offset: iced::Vector::new(0.0, 1.0),
                blur_radius: 0.0,
            },
            ..Default::default()
        })
        .into()
}

fn nav_button<'a>(
    p: Palette,
    label: &'static str,
    key: &'static str,
    page: Page,
    active: bool,
) -> Element<'a, Message> {
    button(
        row![text(label).size(13), keycap(p, key)]
            .spacing(6)
            .align_y(Alignment::Center),
    )
    .padding([4, 8])
    .on_press(Message::Page(page))
    .style(move |_, status| button::Style {
        background: active.then_some(p.surface.into()),
        text_color: if active || status == button::Status::Hovered {
            p.ink
        } else {
            p.muted
        },
        border: iced::Border {
            color: if active { p.line } else { Color::TRANSPARENT },
            width: 1.0,
            radius: 6.0.into(),
        },
        shadow: iced::Shadow::default(),
    })
    .into()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    /// Surface fill, hairline border; accent border on hover.
    Normal,
    /// Accent fill; at most one per screen area.
    Primary,
    /// Destructive confirmation.
    Danger,
}

/// (background, text, border) for a button kind.
fn button_colors(p: Palette, kind: Kind, hovered: bool) -> (Color, Color, Color) {
    match kind {
        Kind::Normal => (p.surface, p.ink, if hovered { p.accent } else { p.line }),
        Kind::Primary => (p.accent, p.accent_ink, p.accent),
        Kind::Danger => (p.danger, p.surface, p.danger),
    }
}

/// Disabled buttons (`message: None`) render at 40% opacity.
fn btn<'a>(
    p: Palette,
    label: &'static str,
    message: Option<Message>,
    kind: Kind,
) -> Element<'a, Message> {
    button(
        text(label)
            .size(13)
            .font(weight(iced::font::Weight::Semibold)),
    )
    .padding([5, 10])
    .on_press_maybe(message)
    .style(move |_, status| {
        let (bg, fg, border) = button_colors(p, kind, status == button::Status::Hovered);
        let alpha = if status == button::Status::Disabled {
            0.4
        } else {
            1.0
        };
        button::Style {
            background: Some(bg.scale_alpha(alpha).into()),
            text_color: fg.scale_alpha(alpha),
            border: iced::Border {
                color: border.scale_alpha(alpha),
                width: 1.0,
                radius: 6.0.into(),
            },
            shadow: iced::Shadow::default(),
        }
    })
    .into()
}

fn input_style(p: Palette, status: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: p.surface.into(),
        border: iced::Border {
            color: if status == text_input::Status::Focused {
                p.accent
            } else {
                p.line
            },
            width: if status == text_input::Status::Focused {
                2.0
            } else {
                1.0
            },
            radius: 6.0.into(),
        },
        icon: p.muted,
        placeholder: p.muted,
        value: p.ink,
        selection: mix(p.accent, p.surface, 0.3),
    }
}

fn checkbox_style(p: Palette, status: checkbox::Status) -> checkbox::Style {
    let checked = match status {
        checkbox::Status::Active { is_checked }
        | checkbox::Status::Hovered { is_checked }
        | checkbox::Status::Disabled { is_checked } => is_checked,
    };
    checkbox::Style {
        background: if checked { p.accent } else { p.surface }.into(),
        icon_color: p.accent_ink,
        border: iced::Border {
            color: if checked { p.accent } else { p.muted },
            width: 1.0,
            radius: 3.0.into(),
        },
        text_color: Some(p.ink),
    }
}

fn radio_style(p: Palette, status: radio::Status) -> radio::Style {
    let selected = match status {
        radio::Status::Active { is_selected } | radio::Status::Hovered { is_selected } => {
            is_selected
        }
    };
    radio::Style {
        background: p.surface.into(),
        dot_color: p.accent,
        border_width: 1.0,
        border_color: if selected { p.accent } else { p.muted },
        text_color: Some(p.ink),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_statuses() {
        assert!(is_active("Running (PID 42)"));
        assert!(is_active("Logged in (portal returned LIVE)"));
        assert!(is_starting("Starting (PID 42)"));
        for idle in [
            "Starting (PID 42)",
            "Stopped",
            "Failed",
            "Exited",
            "Port already in use (not managed)",
        ] {
            assert!(!is_active(idle), "{idle}");
        }
    }

    #[test]
    fn normal_and_danger_buttons_are_not_primary() {
        let p = palette("light", "oxide", false);
        assert_eq!(button_colors(p, Kind::Normal, false).0, p.surface);
        assert_eq!(button_colors(p, Kind::Danger, false).0, p.danger);
        assert_ne!(button_colors(p, Kind::Danger, false).0, p.accent);
    }

    #[test]
    fn palettes_differ_by_accent_and_mode() {
        let mut seen = Vec::new();
        for (accent, ..) in ACCENTS {
            let light = palette("light", accent, true);
            let dark = palette("dark", accent, false);
            assert_ne!(light, dark, "{accent}");
            assert!(!seen.contains(&light.accent), "{accent}");
            seen.push(light.accent);
        }
        assert_eq!(
            palette("system", "oxide", true),
            palette("dark", "oxide", false)
        );
        assert_eq!(
            palette("bogus", "bogus", false),
            palette("light", "oxide", true)
        );
    }

    #[test]
    fn filter_matches_titles() {
        assert_eq!(visible_rows("maria", false), vec![Row::Component(1)]);
        assert_eq!(visible_rows("", false).len(), 6);
        assert!(visible_rows("x", true).is_empty());
        assert_eq!(visible_rows("quit", true), vec![Row::Quit, Row::Force]);
    }

    #[test]
    fn highlight_clamps_to_visible_rows() {
        assert_eq!(clamp_highlight(Some(5), 1), Some(0));
        assert_eq!(clamp_highlight(Some(2), 0), None);
        assert_eq!(clamp_highlight(None, 3), None);
    }

    #[test]
    fn shortcuts() {
        use iced::keyboard::{key::Named, Key as K, Modifiers};
        let key = |s: &str| K::Character(s.into());
        assert!(matches!(
            shortcut(&key("2"), Modifiers::CTRL, false),
            Some(Message::Page(Page::Logs))
        ));
        assert!(matches!(
            shortcut(&key("k"), Modifiers::CTRL, false),
            Some(Message::Key(Key::Find))
        ));
        assert!(matches!(
            shortcut(&key("/"), Modifiers::empty(), false),
            Some(Message::Key(Key::Find))
        ));
        assert!(shortcut(&key("/"), Modifiers::empty(), true).is_none());
        assert!(matches!(
            shortcut(&K::Named(Named::Escape), Modifiers::empty(), true),
            Some(Message::Key(Key::Escape))
        ));
        assert!(matches!(
            shortcut(&K::Named(Named::Enter), Modifiers::SHIFT, false),
            Some(Message::Key(Key::Enter { shift: true }))
        ));
        assert!(shortcut(&key("2"), Modifiers::empty(), false).is_none());
        assert!(shortcut(&key("4"), Modifiers::CTRL, false).is_none());
        assert!(shortcut(&key("F"), Modifiers::CTRL | Modifiers::SHIFT, false).is_none());
    }
}
