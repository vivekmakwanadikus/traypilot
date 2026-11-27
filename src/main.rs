#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod engine;
mod platform;
mod updater;

use config::Config;
use engine::{Command, Event, NAMES};
use iced::{
    widget::{
        button, checkbox, column, container, horizontal_rule, row, scrollable, text, text_input,
    },
    window, Element, Length, Subscription, Task, Theme,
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
#[derive(Debug, Clone)]
enum Message {
    Tick,
    WindowOpened(window::Id),
    WindowClose(window::Id),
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
}

struct App {
    config: Config,
    draft: Config,
    page: Page,
    window: Option<window::Id>,
    opening: bool,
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
        .theme(|_, _| Theme::Dark)
        .run_with(move || {
            let mut app = App {
                draft: config.clone(),
                config,
                page: Page::Dashboard,
                window: None,
                opening: false,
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
            min_size: Some(iced::Size::new(850.0, 600.0)),
            exit_on_close_request: false,
            ..Default::default()
        });
        task.map(Message::WindowOpened)
    }
    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            iced::time::every(Duration::from_millis(500)).map(|_| Message::Tick),
            iced::event::listen_with(|event, _, id| match event {
                iced::Event::Window(window::Event::CloseRequested) => {
                    Some(Message::WindowClose(id))
                }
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
            }
            Message::WindowClose(id) => {
                self.window = None;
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
            Message::Page(page) => self.page = page,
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
        }
        Task::none()
    }
    fn view(&self, _: window::Id) -> Element<'_, Message> {
        let nav = column![
            text("TP / CONTROL").size(14),
            text("TrayPilot").size(24),
            text(format!("v{} · Windows x64", env!("CARGO_PKG_VERSION"))).size(13),
            horizontal_rule(1),
            button("Dashboard")
                .on_press(Message::Page(Page::Dashboard))
                .width(Length::Fill),
            button("Logs")
                .on_press(Message::Page(Page::Logs))
                .width(Length::Fill),
            button("Settings")
                .on_press(Message::Page(Page::Settings))
                .width(Length::Fill),
            text("Closing the window keeps the app running in the tray.").size(13),
            button("Quit gracefully").on_press(Message::Quit),
        ]
        .spacing(16)
        .width(210);
        let body: Element<'_, Message> = match self.page {
            Page::Dashboard => self.dashboard(),
            Page::Logs => {
                let mut lines = column![
                    text("Activity log").size(30),
                    text("Latest 500 events. Rotating log files are kept in your local app data.")
                        .size(14)
                ]
                .spacing(10);
                for line in self.logs.iter().rev() {
                    lines = lines.push(text(line).size(13));
                }
                scrollable(lines).height(Length::Fill).into()
            }
            Page::Settings => self.settings(),
        };
        container(row![nav, container(body).padding(24).width(Length::Fill)].spacing(24))
            .padding(24)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
    fn dashboard(&self) -> Element<'_, Message> {
        let mut content = column![
            text("Your background workspace").size(32),
            text("Databases, network login, and your helper — one place to see what is running."),
            button("Start enabled components").on_press(Message::StartEnabled),
            horizontal_rule(1)
        ]
        .spacing(18);
        for (i, name) in NAMES.into_iter().enumerate() {
            let mut controls =
                row![button(if i == 2 { "Log in" } else { "Start" }).on_press(Message::Start(i))]
                    .spacing(8);
            if i != 2 {
                controls = controls.push(button("Stop").on_press(Message::Stop(i)));
            }
            content = content.push(
                container(
                    row![
                        column![text(name).size(21), text(&self.status[i]).size(14)]
                            .spacing(6)
                            .width(Length::Fill),
                        controls
                    ]
                    .align_y(iced::Alignment::Center),
                )
                .padding(18)
                .style(container::rounded_box),
            );
        }
        content = content
            .push(horizontal_rule(1))
            .push(text("Updates").size(22))
            .push(text(&self.update_text).size(14))
            .push(button("Check for updates").on_press(Message::CheckUpdate));
        if self.update_available {
            content =
                content.push(button("Install update and restart").on_press(Message::InstallUpdate));
        }
        content = content
            .push(button("Shutdown troubleshooting / force quit").on_press(Message::ConfirmForce));
        if self.force_confirmation {
            content = content.push(text("Force quit abruptly terminates only app-owned database processes and can cause data loss. Use after graceful shutdown fails."))
                .push(button("Confirm force quit").on_press(Message::ForceQuit));
        }
        scrollable(content).into()
    }
    fn settings(&self) -> Element<'_, Message> {
        let field = |label: &'static str, key: String, value: &str| -> Element<'_, Message> {
            column![
                text(label).size(13),
                text_input(label, value).on_input(move |v| Message::Field(key.clone(), v))
            ]
            .spacing(5)
            .into()
        };
        let mut settings = column![text("Settings").size(30),
            text("Save applies to future starts. Stop a running component before changing its paths or port."),
            checkbox("Start app at Windows sign-in", self.draft.sign_in).on_toggle(Message::SignIn),
            field("Sign-in delay (seconds)", "delay".into(), &self.draft.delay_seconds),
            text("Automatically run at sign-in").size(21)].spacing(14);
        for (i, name) in NAMES.into_iter().enumerate() {
            settings = settings.push(
                checkbox(name, self.draft.startup[i]).on_toggle(move |on| Message::Toggle(i, on)),
            );
        }
        for (name, label, db) in [
            ("mysql", "MySQL", &self.draft.mysql),
            ("maria", "MariaDB", &self.draft.maria),
        ] {
            settings = settings.push(horizontal_rule(1)).push(text(label).size(23));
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
        settings = settings.push(horizontal_rule(1)).push(text("Sophos").size(23))
            .push(field("Portal URL", "portal".into(), &self.draft.portal_url))
            .push(text("Uses PORTAL_USER and PORTAL_PASS from your Windows environment. Restart the app after changing them."))
            .push(checkbox("Allow self-signed portal certificates (matches existing script)", self.draft.portal_skip_tls_validation).on_toggle(Message::SkipTls))
            .push(horizontal_rule(1)).push(text("PowerShell helper").size(23))
            .push(field("PowerShell 7 executable", "pwsh".into(), &self.draft.pwsh))
            .push(horizontal_rule(1)).push(text("Release updates").size(23))
            .push(field("Public GitHub repository (owner/repository)", "repository".into(), &self.draft.repository))
            .push(checkbox("Automatically check, install, and restart for updates", self.draft.auto_update).on_toggle(Message::AutoUpdate))
            .push(text("Updates preserve running components. Automatic checks run after 30 seconds, then every 6 hours. Signed release configuration is required."))
            .push(button("Save settings").on_press(Message::Save));
        scrollable(settings).into()
    }
}
