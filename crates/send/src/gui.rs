//! The window of `faderust-send`: pick the sound, pick the computer, pair once
//! with its code, press start.

use std::time::Duration;

use iced::widget::{button, column, container, progress_bar, row, space, text};
use iced::{Background, Element, Length, Subscription, Task, Theme};

use crate::link::{self, Found};
use crate::media;
use crate::source::{open, pick, sources, Running};
use crate::style::{
    self, accent, border, card_bg, danger, muted_color, signal, text_color, Look, BOLD,
};
use crate::update;

/// What the window remembers between runs: sound, computer, typed address.
#[derive(Default)]
struct Remembered {
    device: Option<String>,
    computer: Option<String>,
    address: String,
}

fn settings_path() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config"))
        })?;
    Some(base.join("faderust-send").join("window.txt"))
}

fn load_remembered() -> Remembered {
    let text = settings_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let mut r = Remembered::default();
    for line in text.lines() {
        match line.split_once('=') {
            Some(("device", v)) if !v.is_empty() => r.device = Some(v.to_string()),
            Some(("computer", v)) if !v.is_empty() => r.computer = Some(v.to_string()),
            Some(("address", v)) => r.address = v.to_string(),
            _ => {}
        }
    }
    r
}

fn save_remembered(s: &Sender) {
    let Some(path) = settings_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = format!(
        "device={}\ncomputer={}\naddress={}\n",
        s.device.clone().unwrap_or_default(),
        s.computer.clone().unwrap_or_default(),
        s.address.trim()
    );
    let _ = std::fs::write(path, text);
}

/// How the status line is coloured.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tone {
    #[default]
    Info,
    Good,
    Bad,
}

/// What the window shows and does.
#[derive(Default)]
pub struct Sender {
    devices: Vec<String>,
    device: Option<String>,
    found: Vec<Found>,
    saved: Vec<(String, String, String)>,
    computer: Option<String>,
    code: String,
    /// An address typed by hand (optional), searched in addition.
    address: String,
    searching: bool,
    stream: Option<Running>,
    /// Listens for pause / play from Faderust while sending.
    listener: Option<media::Listener>,
    /// Where to send pause / play to: Faderust's address, the pairing token and key.
    peer: Option<(std::net::IpAddr, String, [u8; 32])>,
    /// What the sound was like a moment ago, 0.0..=1.0 (for the level bar).
    level: f32,
    /// Counts the streams started, so the end of an old one is ignored.
    generation: u32,
    status: String,
    tone: Tone,
    /// A newer sender on offer, and whether a manual check is running.
    update: Option<update::Update>,
    checking: bool,
    test_channel: bool,
}

impl Sender {
    /// Stops the sound and everything that belongs to it.
    fn halt(&mut self) {
        self.stream = None;
        self.listener = None;
        self.peer = None;
        self.level = 0.0;
    }

    fn say(&mut self, tone: Tone, text: impl Into<String>) {
        self.tone = tone;
        self.status = text.into();
    }

    /// Reads the list of sounds again and keeps the choice if it is still there.
    fn refresh_devices(&mut self) {
        let host = cpal::default_host();
        self.devices = sources(&host).into_iter().map(|s| s.label).collect();
        let keep = self
            .device
            .as_ref()
            .filter(|d| self.devices.contains(d))
            .cloned();
        self.device = keep.or_else(|| self.devices.first().cloned());
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Search,
    Searched(Result<Vec<Found>, String>),
    Device(String),
    Computer(String),
    Code(String),
    Address(String),
    Start,
    Paired(Result<(String, String, String), String>),
    Stop,
    /// Pause / play on the Faderust computer.
    RemoteMedia,
    Ended(u32, String),
    Tick,
    Check,
    Checked(Result<Option<update::Update>, String>),
    TestChannel(bool),
    Install,
    Installed(Result<std::path::PathBuf, String>),
}

pub fn run() -> Result<(), String> {
    iced::application(boot, update, view)
        .title("Faderust Sender")
        .theme(theme)
        .subscription(subscription)
        .window_size((460.0, 600.0))
        .run()
        .map_err(|e| e.to_string())
}

/// The Faderust look: the same palette functions the mixer uses.
fn theme(_: &Sender) -> Theme {
    Theme::custom(
        "Faderust".to_string(),
        iced::theme::Palette {
            background: style::bg(),
            text: text_color(),
            primary: accent(),
            success: signal(),
            warning: style::amber(),
            danger: danger(),
        },
    )
}

/// The level bar is read a few times a second while sending.
fn subscription(s: &Sender) -> Subscription<Message> {
    if s.stream.is_some() {
        Subscription::run(ticks)
    } else {
        Subscription::none()
    }
}

/// A tick every 60 ms. iced's own timer needs an async runtime this program
/// does not carry, so a small thread counts the time.
fn ticks() -> impl iced::futures::Stream<Item = Message> {
    use iced::futures::{SinkExt, StreamExt};
    iced::stream::channel(1, async |mut out| {
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded::<()>();
        std::thread::spawn(move || {
            while tx.unbounded_send(()).is_ok() {
                std::thread::sleep(Duration::from_millis(60));
            }
        });
        while rx.next().await.is_some() {
            let _ = out.send(Message::Tick).await;
        }
    })
}

fn boot() -> (Sender, Task<Message>) {
    let remembered = load_remembered();
    let mut state = Sender {
        device: remembered.device,
        computer: remembered.computer,
        address: remembered.address,
        saved: link::saved(),
        test_channel: update::test_channel(),
        searching: true,
        ..Sender::default()
    };
    state.refresh_devices();
    state.say(Tone::Info, "Suche Faderust im Netz …");
    let extra = state.address.trim().parse::<std::net::IpAddr>().ok();
    (
        state,
        Task::batch([
            Task::perform(async move { link::search(extra) }, Message::Searched),
            Task::perform(async { update::check() }, Message::Checked),
        ]),
    )
}

fn update(s: &mut Sender, m: Message) -> Task<Message> {
    match m {
        Message::Search => {
            s.searching = true;
            s.refresh_devices();
            s.say(Tone::Info, "Suche Faderust im Netz …");
            let extra = s.address.trim().parse::<std::net::IpAddr>().ok();
            Task::perform(async move { link::search(extra) }, Message::Searched)
        }
        Message::Address(a) => {
            s.address = a;
            save_remembered(s);
            Task::none()
        }
        Message::Searched(res) => {
            s.searching = false;
            match res {
                Ok(found) => {
                    if found.is_empty() {
                        s.say(
                            Tone::Bad,
                            "Faderust nicht gefunden. In Faderust den Netzwerk-Eingang \
                             einrichten, Firewall (UDP 6981) prüfen oder die IP eintragen.",
                        );
                    } else {
                        s.say(Tone::Good, "Faderust gefunden.");
                    }
                    // Keep the chosen computer if it answered again.
                    let keep = s
                        .computer
                        .as_ref()
                        .filter(|c| found.iter().any(|f| &f.name == *c))
                        .cloned();
                    s.computer = keep.or_else(|| found.first().map(|f| f.name.clone()));
                    s.found = found;
                }
                Err(e) => s.say(Tone::Bad, e),
            }
            Task::none()
        }
        Message::Device(d) => {
            s.device = Some(d);
            save_remembered(s);
            Task::none()
        }
        Message::Computer(c) => {
            s.computer = Some(c);
            save_remembered(s);
            Task::none()
        }
        Message::Code(c) => {
            s.code = c.chars().filter(char::is_ascii_digit).take(6).collect();
            Task::none()
        }
        Message::Start => start(s),
        Message::Paired(res) => match res {
            Ok((computer, token, key)) => {
                let _ = link::save(&computer, &token, &key);
                s.saved = link::saved();
                s.code.clear();
                start(s)
            }
            Err(e) => {
                s.say(Tone::Bad, e);
                Task::none()
            }
        },
        Message::Tick => {
            if let Some(running) = &s.stream {
                // Falls slowly, rises at once.
                let now = running.take_level();
                s.level = if now > s.level { now } else { s.level * 0.85 };
            }
            Task::none()
        }
        Message::Check => {
            s.checking = true;
            s.say(Tone::Info, "Suche nach Updates …");
            Task::perform(async { update::check() }, Message::Checked)
        }
        Message::Checked(res) => {
            let manual = std::mem::take(&mut s.checking);
            match res {
                Ok(Some(u)) => {
                    s.say(Tone::Good, format!("Update {} verfügbar.", u.version));
                    s.update = Some(u);
                }
                Ok(None) => {
                    s.update = None;
                    if manual {
                        s.say(Tone::Good, "Der Sender ist aktuell.");
                    }
                }
                Err(e) => {
                    if manual {
                        s.say(Tone::Bad, e);
                    }
                }
            }
            Task::none()
        }
        Message::TestChannel(on) => {
            s.test_channel = on;
            if let Err(e) = update::set_test_channel(on) {
                s.say(Tone::Bad, e);
            }
            s.update = None;
            s.checking = true;
            Task::perform(async { update::check() }, Message::Checked)
        }
        Message::Install => {
            let Some(u) = s.update.clone() else {
                return Task::none();
            };
            // The sound stops: the program starts again with the new version.
            s.halt();
            s.say(Tone::Info, format!("Installiere {} …", u.version));
            Task::perform(async move { update::install(&u) }, Message::Installed)
        }
        Message::Installed(res) => {
            match res {
                Ok(exe) => {
                    if std::process::Command::new(exe).spawn().is_ok() {
                        std::process::exit(0);
                    }
                    s.say(
                        Tone::Good,
                        "Update installiert. Bitte faderust-send neu starten.",
                    );
                }
                Err(e) => s.say(Tone::Bad, e),
            }
            Task::none()
        }
        Message::Stop => {
            s.halt();
            s.say(Tone::Info, "Gestoppt.");
            Task::none()
        }
        Message::RemoteMedia => {
            if let Some((ip, token, key)) = &s.peer {
                match media::send_to_faderust(
                    *ip,
                    token,
                    key,
                    faderust_engine::net::media::Cmd::Toggle,
                ) {
                    Ok(()) => s.say(Tone::Info, "Pause / Weiter an Windows geschickt."),
                    Err(e) => s.say(Tone::Bad, e),
                }
            }
            Task::none()
        }
        Message::Ended(gen, e) => {
            if gen == s.generation {
                s.halt();
                if e.is_empty() {
                    s.say(Tone::Info, "Gestoppt.");
                } else {
                    s.say(Tone::Bad, format!("Gestoppt: {e}"));
                }
            }
            Task::none()
        }
    }
}

/// Starts sending: with the saved pairing at once, otherwise pairs first.
fn start(s: &mut Sender) -> Task<Message> {
    let Some(computer) = s.computer.clone() else {
        s.say(Tone::Bad, "Kein Rechner gewählt. Erst suchen.");
        return Task::none();
    };
    let Some(found) = s.found.iter().find(|f| f.name == computer).cloned() else {
        s.say(Tone::Bad, "Der Rechner antwortet nicht. Erneut suchen?");
        return Task::none();
    };
    if let Some((_, token, key)) = s.saved.iter().find(|(c, _, _)| *c == computer).cloned() {
        return begin(s, found, token, key);
    }
    if s.code.len() != 6 {
        s.say(
            Tone::Bad,
            format!("Koppeln: Code von \"{computer}\" eingeben (6 Ziffern)."),
        );
        return Task::none();
    }
    let code = s.code.clone();
    s.say(Tone::Info, "Koppeln …");
    Task::perform(
        async move {
            let (token, key) = link::pair(found.ip, &computer, &code, &link::own_name())?;
            Ok((computer, token, key))
        },
        Message::Paired,
    )
}

fn begin(s: &mut Sender, found: Found, token: String, key: String) -> Task<Message> {
    let host = cpal::default_host();
    let Ok(source) = pick(&host, s.device.as_deref()) else {
        s.say(Tone::Bad, "Keine Tonquelle gefunden.");
        return Task::none();
    };
    let addr = std::net::SocketAddr::new(found.ip, faderust_engine::net::PORT);
    let key_bytes: Option<[u8; 32]> =
        faderust_engine::net::secure::from_hex(&key).and_then(|k| k.try_into().ok());
    let token_copy = token.clone();
    match open(&source, addr, token, key) {
        Ok((running, errors)) => {
            s.stream = Some(running);
            // Pause / play both ways; the sound still goes if this fails.
            s.listener = key_bytes
                .and_then(|k| media::Listener::start(found.ip, token_copy.clone(), k).ok());
            s.peer = key_bytes.map(|k| (found.ip, token_copy, k));
            s.generation += 1;
            s.level = 0.0;
            s.say(Tone::Good, format!("Sendet an \"{}\".", found.name));
            let gen = s.generation;
            Task::perform(
                async move { (gen, errors.recv().unwrap_or_default()) },
                |(gen, e)| Message::Ended(gen, e),
            )
        }
        Err(e) => {
            s.say(Tone::Bad, e);
            Task::none()
        }
    }
}

/// A dark card with a small heading.
fn card<'a>(title: &'a str, body: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(
        column![
            text(title).size(12).font(BOLD).color(muted_color()),
            body.into()
        ]
        .spacing(10)
        .width(Length::Fill),
    )
    .padding(14)
    .width(Length::Fill)
    .style(|_| container::Style {
        background: Some(Background::Color(card_bg())),
        border: iced::Border {
            color: border(),
            width: 1.0,
            radius: 4.0.into(),
        },
        ..container::Style::default()
    })
    .into()
}

fn view(s: &Sender) -> Element<'_, Message> {
    let sending = s.stream.is_some();
    let computers: Vec<String> = s.found.iter().map(|f| f.name.clone()).collect();
    let need_code = !sending
        && s.computer
            .as_ref()
            .is_some_and(|c| !s.saved.iter().any(|(n, _, _)| n == c));

    let header = row![
        text("FADERUST").size(13).font(BOLD).color(text_color()),
        text("SENDER").size(13).font(BOLD).color(accent()),
        space::horizontal(),
        text(format!("v{}", env!("CARGO_PKG_VERSION")))
            .size(12)
            .color(muted_color()),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);

    let mut source = column![
        style::pick(s.devices.clone(), s.device.clone(), Message::Device)
            .placeholder("Kein Ausgang gefunden")
            .width(Length::Fill)
    ]
    .spacing(10);
    if sending {
        // The bar shows that sound is going out, like the LEDs in Faderust.
        source = source.push(progress_bar(0.0..=1.0, s.level.sqrt()).girth(8).style(
            |_: &Theme| progress_bar::Style {
                background: Background::Color(style::well()),
                bar: Background::Color(signal()),
                border: iced::Border {
                    color: border(),
                    width: 1.0,
                    radius: 2.0.into(),
                },
            },
        ));
    }

    let dot = |on: bool| {
        text("●")
            .size(14)
            .color(if on { signal() } else { muted_color() })
    };
    let mut target = column![row![
        dot(!s.found.is_empty()),
        style::pick(computers, s.computer.clone(), Message::Computer)
            .placeholder(if s.searching {
                "Suche …"
            } else {
                "Nichts gefunden"
            })
            .width(Length::Fill),
        button(
            text(if s.searching { "…" } else { "Suchen" })
                .size(13)
                .font(BOLD)
        )
        .style(style::flat(Look::Secondary))
        .on_press_maybe((!s.searching).then_some(Message::Search)),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center)]
    .spacing(10);
    if need_code {
        target = target.push(
            style::input("Code aus Faderust (6 Ziffern)", &s.code)
                .on_input(Message::Code)
                .on_submit(Message::Start)
                .width(Length::Fill),
        );
    }
    target = target.push(
        style::input(
            "IP, falls Faderust nicht gefunden wird (optional)",
            &s.address,
        )
        .on_input(Message::Address)
        .on_submit(Message::Search)
        .size(13)
        .width(Length::Fill),
    );

    let media_button = sending.then(|| {
        button(text("Windows: Pause / Weiter").size(13).font(BOLD))
            .style(style::flat(Look::Secondary))
            .on_press(Message::RemoteMedia)
    });
    let go = if sending {
        button(
            text("STOPP")
                .size(15)
                .font(BOLD)
                .width(Length::Fill)
                .center(),
        )
        .style(style::key(Look::Danger))
        .on_press(Message::Stop)
    } else {
        button(
            text("START")
                .size(15)
                .font(BOLD)
                .width(Length::Fill)
                .center(),
        )
        .style(style::key(Look::Primary))
        .on_press_maybe((s.computer.is_some() && !s.devices.is_empty()).then_some(Message::Start))
    }
    .width(Length::Fill)
    .padding(10);

    let colour = match s.tone {
        Tone::Info => muted_color(),
        Tone::Good => signal(),
        Tone::Bad => danger(),
    };
    let status = text(s.status.clone()).size(13).color(colour);

    let update_button = match &s.update {
        Some(u) => button(
            text(format!("Installieren {}", u.version))
                .size(12)
                .font(BOLD),
        )
        .style(style::flat(Look::Primary))
        .on_press(Message::Install),
        None => button(text("Nach Updates suchen").size(12).font(BOLD))
            .style(style::flat(Look::Secondary))
            .on_press_maybe((!s.checking).then_some(Message::Check)),
    };
    let footer = row![
        update_button,
        style::check(s.test_channel)
            .label("Testversionen")
            .size(16)
            .text_size(12)
            .on_toggle(Message::TestChannel),
    ]
    .spacing(16)
    .align_y(iced::Alignment::Center);

    column![
        header,
        card("TON", source),
        card("FADERUST-RECHNER", target),
        go,
        status,
        column(media_button.into_iter().map(Element::from)),
        space::vertical(),
        footer,
    ]
    .spacing(14)
    .padding(20)
    .into()
}
