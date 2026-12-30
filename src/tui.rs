//! The dashboard shown by plain `linugon`.

use crate::config::Config;
use crate::service::{self, Service, Status};
use crate::addsite::{Form, Reply};
use crate::privilege::{Auth, WRONG_PASSWORD};
use crate::{fetch, mysql, node, php, vhost};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, List, ListItem, ListState, Padding, Paragraph, Row, Table, TableState};
use ratatui::{DefaultTerminal, Frame};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

const SPIN: [&str; 8] = ["⣾", "⣽", "⣻", "⢿", "⡿", "⣟", "⣯", "⣷"];

type Outcome = Result<String, String>;

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Php,
    Node,
    Mysql,
}

struct App {
    cfg: Config,
    rows: Vec<(Service, Status)>,
    php: String,
    node: String,
    table: TableState,
    menu: Option<(Menu, Vec<String>, ListState)>,
    form: Option<Form>,
    busy: Option<(String, Instant)>,
    message: Option<Outcome>,
    tx: Sender<Outcome>,
    rx: Receiver<Outcome>,
}

impl App {
    fn new() -> Result<App> {
        let (tx, rx) = channel();
        let mut a = App {
            cfg: Config::load()?,
            rows: vec![],
            php: String::new(),
            node: String::new(),
            table: TableState::default().with_selected(Some(0)),
            menu: None,
            form: None,
            busy: None,
            message: None,
            tx,
            rx,
        };
        a.refresh();
        Ok(a)
    }

    fn refresh(&mut self) {
        if let Ok(c) = Config::load() {
            self.cfg = c;
        }
        self.rows = Service::ALL.into_iter().map(|s| (s, s.status(&self.cfg))).collect();
        self.php = php::current().unwrap_or_else(|| "none".into());
        self.node = node::current().unwrap_or_else(|| "none".into());
    }

    fn selected(&self) -> (Service, &Status) {
        let (s, st) = &self.rows[self.table.selected().unwrap_or(0).min(self.rows.len() - 1)];
        (*s, st)
    }

    /// Run one action in the background.
    fn spawn(&mut self, label: String, job: impl FnOnce() -> Result<String> + Send + 'static) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some((label, Instant::now()));
        self.message = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job().map_err(|e| format!("{e:#}")));
        });
    }

    fn all(&mut self, start: bool) {
        let label = if start { "Starting all services" } else { "Stopping all services" };
        self.spawn(label.into(), move || if start { start_all() } else { stop_all() });
    }

    fn open(&mut self, m: Menu) {
        let (items, cur) = match m {
            Menu::Php => (php::installed(), &self.php),
            Menu::Node => (node::installed_names(), &self.node),
            Menu::Mysql => (mysql::installed(), &self.cfg.mysql_version),
        };
        if items.is_empty() {
            self.message = Some(Err("No versions are installed".into()));
            return;
        }
        let at = items.iter().position(|i| i == cur).unwrap_or(0);
        self.menu = Some((m, items, ListState::default().with_selected(Some(at))));
    }

    fn step(&mut self, down: bool) {
        let next = |i: Option<usize>, n: usize| (i.unwrap_or(0) + if down { 1 } else { n - 1 }) % n;
        match &mut self.menu {
            Some((_, items, s)) => s.select(Some(next(s.selected(), items.len()))),
            None => self.table.select(Some(next(self.table.selected(), self.rows.len()))),
        }
    }

    fn form_key(&mut self, k: KeyEvent) {
        let Some(form) = &mut self.form else { return };
        match form.key(k) {
            Reply::Stay => {}
            Reply::Close => self.form = None,
            Reply::Submit => {
                form.checking = true;
                let auth = form.take_password().map(Auth::Password).unwrap_or(Auth::Cached);
                let (path, domain) = (form.path.display().to_string(), form.domain());
                self.spawn(format!("Adding {domain}"), move || vhost::add(&path, &domain, None, &auth));
            }
        }
    }

    /// Show a result, or retry the password.
    fn finish(&mut self, outcome: Outcome) {
        self.busy = None;
        if let Some(form) = &mut self.form {
            if form.checking && outcome.as_ref().is_err_and(|e| e == WRONG_PASSWORD) {
                form.checking = false;
                form.error = WRONG_PASSWORD.into();
                return;
            }
            self.form = None;
        }
        self.message = Some(outcome);
        self.refresh();
    }

    /// Returns true to quit.
    fn key(&mut self, k: KeyEvent) -> bool {
        if self.form.is_some() {
            self.form_key(k);
            return false;
        }
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => self.step(false),
            KeyCode::Down | KeyCode::Char('j') => self.step(true),
            _ if self.menu.is_some() => match k.code {
                KeyCode::Enter => {
                    let (m, items, s) = self.menu.take().unwrap();
                    let v = items[s.selected().unwrap_or(0)].clone();
                    self.spawn(format!("Switching to {v}"), move || match m {
                        Menu::Php => php::switch(&v),
                        Menu::Node => node::switch(&v),
                        Menu::Mysql => mysql::switch(&v),
                    });
                }
                KeyCode::Esc | KeyCode::Char('q') => self.menu = None,
                _ => {}
            },
            KeyCode::Char('q') | KeyCode::Esc => return true,
            KeyCode::Tab if self.busy.is_none() => self.form = Some(Form::new()),
            KeyCode::Char('a') => self.all(true),
            KeyCode::Char('x') => self.all(false),
            KeyCode::Char('p') => self.open(Menu::Php),
            KeyCode::Char('n') => self.open(Menu::Node),
            KeyCode::Char('m') => self.open(Menu::Mysql),
            KeyCode::Enter | KeyCode::Char(' ') => {
                let (s, st) = self.selected();
                if st.pid.is_some() {
                    self.spawn(format!("Stopping {}", s.name()), move || service::stop(s));
                } else {
                    self.spawn(format!("Starting {}", s.name()), move || service::start(s));
                }
            }
            KeyCode::Char('r') => {
                let s = self.selected().0;
                self.spawn(format!("Restarting {}", s.name()), move || service::restart(s));
            }
            _ => {}
        }
        false
    }
}

pub fn start_all() -> Result<String> {
    let (mut ok, mut bad) = (vec![], vec![]);
    for s in service::default_set()? {
        match service::start(s) {
            Ok(m) => ok.push(m),
            Err(e) => bad.push(format!("{e:#}")),
        }
    }
    join(ok, bad)
}

pub fn stop_all() -> Result<String> {
    let (mut ok, mut bad) = (vec![], vec![]);
    for s in Service::ALL.into_iter().filter(|s| s.installed()) {
        match service::stop(s) {
            Ok(m) => ok.push(m),
            Err(e) => bad.push(format!("{e:#}")),
        }
    }
    join(ok, bad)
}

fn join(mut ok: Vec<String>, bad: Vec<String>) -> Result<String> {
    if bad.is_empty() {
        return Ok(ok.join("\n"));
    }
    ok.extend(bad);
    anyhow::bail!(ok.join("\n"))
}

fn uptime(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h {}m", s / 3600, s % 3600 / 60),
        _ => format!("{}d {}h", s / 86400, s % 86400 / 3600),
    }
}

fn panel(title: &str) -> Block<'_> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().dark_gray())
        .title(format!(" {title} ").bold())
        .padding(Padding::horizontal(1))
}

fn draw(f: &mut Frame, a: &mut App) {
    let [head, table, middle, status, keys] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(Service::ALL.len() as u16 + 3),
        Constraint::Min(4),
        Constraint::Length(status_height(a)),
        Constraint::Length(1),
    ])
    .areas(f.area());
    let running = a.rows.iter().filter(|r| r.1.pid.is_some()).count();
    let h = Line::from(vec![
        " LINUGON ".bold().black().on_cyan(),
        format!(" {} ", env!("CARGO_PKG_VERSION")).dark_gray(),
        format!("  {running} running").fg(if running > 0 { Color::Green } else { Color::DarkGray }),
        "   PHP ".dark_gray(),
        a.php.clone().into(),
        "   Node ".dark_gray(),
        a.node.clone().into(),
        "   Web ".dark_gray(),
        a.cfg.web().name().into(),
    ]);
    f.render_widget(h, head);
    draw_table(f, a, table);
    let [logs, sites] = Layout::horizontal([Constraint::Percentage(60), Constraint::Percentage(40)]).areas(middle);
    draw_log(f, a, logs);
    draw_sites(f, a, sites);
    draw_status(f, a, status);
    let mut spans = vec![Span::raw(" ")];
    for (k, d) in [("↑↓", "move"), ("enter", "start/stop"), ("tab", "add site"), ("r", "restart"), ("a", "start all"),
        ("x", "stop all"), ("p", "php"), ("n", "node"), ("m", "mysql"), ("q", "quit")] {
        spans.push(k.cyan().bold());
        spans.push(format!(" {d}  ").dark_gray());
    }
    f.render_widget(Line::from(spans), keys);
    draw_menu(f, a);
    if let Some(form) = &mut a.form {
        form.draw(f, &a.cfg);
    }
}

fn draw_table(f: &mut Frame, a: &mut App, area: Rect) {
    let rows = a.rows.iter().map(|(s, st)| {
        let (dot, state) = match (st.installed, st.pid) {
            (_, Some(_)) => ("●".green(), "running".green()),
            (true, None) => ("○".red(), "stopped".red()),
            _ => ("·".dark_gray(), "not installed".dark_gray()),
        };
        let pid = st.pid.map(|p| p.to_string()).unwrap_or_default();
        let mem = if st.pid.is_some() { format!("{} MB", st.rss_mb) } else { String::new() };
        Row::new(vec![
            Line::from(vec![dot, " ".into(), s.name().bold()]),
            state.into(),
            st.version.clone().into(),
            st.endpoint.clone().into(),
            pid.into(),
            mem.into(),
            st.uptime.map(uptime).unwrap_or_default().into(),
        ])
    });
    let widths = [
        Constraint::Length(11), Constraint::Length(13), Constraint::Length(9), Constraint::Length(13),
        Constraint::Length(8), Constraint::Length(8), Constraint::Min(7),
    ];
    let t = Table::new(rows, widths)
        .header(Row::new(["  Service", "State", "Version", "Listens on", "PID", "Memory", "Uptime"]).dark_gray())
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .block(panel("Services"));
    f.render_stateful_widget(t, area, &mut a.table);
}

fn draw_log(f: &mut Frame, a: &App, area: Rect) {
    let s = a.selected().0;
    let n = area.height.saturating_sub(2) as usize;
    let log = s.main_log();
    let mut text = fetch::tail(&log, n).replace('\t', "  ");
    text.retain(|c| c == '\n' || !c.is_control());
    if text.trim().is_empty() {
        text = "No log entries yet".into();
    }
    let name = log.file_name().unwrap_or_default().to_string_lossy().into_owned();
    f.render_widget(Paragraph::new(text).dark_gray().block(panel(&format!("{} · {name}", s.name()))), area);
}

fn draw_sites(f: &mut Frame, a: &App, area: Rect) {
    let mut lines: Vec<Line> = vec![];
    for v in service::sites() {
        let mut l = vec![Span::raw(service::site_url(&a.cfg, &v.domain))];
        if let Some(p) = v.php {
            l.push(format!("  PHP {p}").dark_gray());
        }
        lines.push(l.into());
    }
    if lines.is_empty() {
        lines.push("No sites yet. Press tab to add one.".dark_gray().into());
    }
    f.render_widget(Paragraph::new(lines).block(panel("Sites")), area);
}

fn status_height(a: &App) -> u16 {
    match &a.message {
        Some(Ok(m)) | Some(Err(m)) => m.lines().count().clamp(1, 8) as u16,
        None => 1,
    }
}

fn draw_status(f: &mut Frame, a: &App, area: Rect) {
    let text = match (&a.busy, &a.message) {
        (Some((label, t)), _) => {
            let i = t.elapsed().as_millis() as usize / 100 % SPIN.len();
            Paragraph::new(format!(" {} {label}…", SPIN[i])).cyan()
        }
        (_, Some(Ok(m))) => Paragraph::new(indent(m)).green(),
        (_, Some(Err(m))) => Paragraph::new(indent(m)).red(),
        _ => Paragraph::new(""),
    };
    f.render_widget(text, area);
}

fn indent(s: &str) -> String {
    s.lines().map(|l| format!(" {l}")).collect::<Vec<_>>().join("\n")
}

fn draw_menu(f: &mut Frame, a: &mut App) {
    let Some((m, items, state)) = &mut a.menu else { return };
    let title = match m {
        Menu::Php => "PHP version",
        Menu::Node => "Node version",
        Menu::Mysql => "MySQL version",
    };
    let [col] = Layout::horizontal([Constraint::Length(28)]).flex(Flex::Center).areas(f.area());
    let [area] = Layout::vertical([Constraint::Length(items.len() as u16 + 2)]).flex(Flex::Center).areas(col);
    f.render_widget(Clear, area);
    let list = List::new(items.iter().map(|i| ListItem::new(i.as_str())))
        .highlight_symbol("❯ ")
        .highlight_style(Style::new().cyan().bold())
        .block(panel(title).border_style(Style::new().cyan()));
    f.render_stateful_widget(list, area, state);
}

pub fn run() -> Result<()> {
    let mut app = App::new()?;
    let mut term = ratatui::init();
    let r = main_loop(&mut term, &mut app);
    ratatui::restore();
    r
}

fn main_loop(term: &mut DefaultTerminal, a: &mut App) -> Result<()> {
    let mut last = Instant::now();
    loop {
        term.draw(|f| draw(f, a))?;
        if let Ok(outcome) = a.rx.try_recv() {
            a.finish(outcome);
        }
        if last.elapsed() > Duration::from_secs(1) {
            a.refresh();
            last = Instant::now();
        }
        if !event::poll(Duration::from_millis(100))? {
            continue;
        }
        let Event::Key(k) = event::read()? else { continue };
        if k.kind == KeyEventKind::Release {
            continue;
        }
        let ctrl_c = k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL);
        // Let a running action finish first.
        if (ctrl_c || a.key(k)) && a.busy.is_none() {
            return Ok(());
        }
    }
}
