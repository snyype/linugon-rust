//! Dashboard form for adding a site.

use crate::{config::Config, paths, privilege, service, vhost};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, List, ListState, Padding, Paragraph};
use ratatui::Frame;
use std::path::{Path, PathBuf};

const ENDINGS: [(&str, &str); 4] = [
    ("test", "Reserved for testing"),
    ("localhost", "Always this computer, no password needed"),
    ("internal", "Reserved for private networks"),
    ("example", "Reserved for examples"),
];

#[derive(PartialEq, Debug)]
pub enum Reply {
    Stay,
    Close,
    Submit,
}

#[derive(PartialEq)]
enum Step {
    Folder,
    Domain,
    Password,
}

struct Folder {
    name: String,
    kind: Option<&'static str>,
    site: Option<String>,
}

pub struct Form {
    step: Step,
    dir: PathBuf,
    folders: Vec<Folder>,
    filter: String,
    list: ListState,
    pub path: PathBuf,
    name: String,
    ending: usize,
    password: String,
    pub error: String,
    pub checking: bool,
}

/// Guess the framework of a folder.
fn kind(d: &Path) -> Option<&'static str> {
    [
        ("artisan", "Laravel"),
        ("bin/console", "Symfony"),
        ("wp-load.php", "WordPress"),
        ("public/index.php", "PHP"),
        ("index.php", "PHP"),
        ("index.html", "HTML"),
    ]
    .into_iter()
    .find(|(f, _)| d.join(f).is_file())
    .map(|(_, k)| k)
}

/// Turn a folder name into a label.
fn slug(s: &str) -> String {
    let dashed: String = s
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let parts: Vec<&str> = dashed.split('-').filter(|p| !p.is_empty()).collect();
    let mut out = parts.join("-");
    out.truncate(63);
    out.trim_end_matches('-').to_string()
}

fn project(root: &str) -> &Path {
    let p = Path::new(root);
    if p.ends_with("public") { p.parent().unwrap_or(p) } else { p }
}

impl Form {
    /// Start beside the first existing site.
    pub fn new() -> Form {
        let near = service::sites().first().and_then(|v| project(&v.root).parent().map(PathBuf::from));
        Form::at(near.filter(|d| d.is_dir()).unwrap_or_else(paths::user_home))
    }

    fn at(dir: PathBuf) -> Form {
        let mut f = Form {
            step: Step::Folder,
            dir,
            folders: vec![],
            filter: String::new(),
            list: ListState::default(),
            path: PathBuf::new(),
            name: String::new(),
            ending: 0,
            password: String::new(),
            error: String::new(),
            checking: false,
        };
        f.load();
        f
    }

    fn load(&mut self) {
        let sites = service::sites();
        self.error.clear();
        self.filter.clear();
        self.folders = match std::fs::read_dir(&self.dir) {
            Ok(r) => r
                .flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| !n.starts_with('.'))
                .map(|name| {
                    let p = self.dir.join(&name);
                    let site = sites.iter().find(|v| project(&v.root) == p).map(|v| v.domain.clone());
                    Folder { kind: kind(&p), site, name }
                })
                .collect(),
            Err(e) => {
                self.error = format!("Cannot open this folder: {e}");
                vec![]
            }
        };
        self.folders.sort_by_key(|f| (f.kind.is_none(), f.name.to_lowercase()));
        self.list.select(Some(0));
    }

    fn shown(&self) -> Vec<&Folder> {
        let want = self.filter.to_lowercase();
        self.folders.iter().filter(|f| f.name.to_lowercase().contains(&want)).collect()
    }

    pub fn domain(&self) -> String {
        if self.name.contains('.') {
            return self.name.clone();
        }
        format!("{}.{}", self.name, ENDINGS[self.ending].0)
    }

    pub fn take_password(&mut self) -> Option<String> {
        (self.step == Step::Password).then(|| std::mem::take(&mut self.password))
    }

    fn up(&mut self) {
        let from = self.dir.file_name().map(|n| n.to_string_lossy().into_owned());
        if let Some(p) = self.dir.parent().map(PathBuf::from) {
            self.dir = p;
            self.load();
            let at = self.folders.iter().position(|f| Some(&f.name) == from.as_ref());
            self.list.select(Some(at.unwrap_or(0)));
        }
    }

    fn choose(&mut self, name: &str) {
        self.path = self.dir.join(name);
        self.name = slug(name);
        self.error.clear();
        self.step = Step::Domain;
    }

    pub fn key(&mut self, k: KeyEvent) -> Reply {
        if self.checking {
            return Reply::Stay;
        }
        if let KeyCode::Char(_) = k.code {
            if k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
                return Reply::Stay;
            }
        }
        match self.step {
            Step::Folder => self.folder_key(k.code),
            Step::Domain => self.domain_key(k.code),
            Step::Password => self.password_key(k.code),
        }
    }

    fn folder_key(&mut self, code: KeyCode) -> Reply {
        let n = self.shown().len();
        let at = self.list.selected().unwrap_or(0);
        let current = self.shown().get(at).map(|f| (f.name.clone(), f.kind.is_some()));
        match (code, current) {
            (KeyCode::Esc, _) if self.filter.is_empty() => return Reply::Close,
            (KeyCode::Esc, _) => self.filter.clear(),
            (KeyCode::Up, _) if n > 0 => self.list.select(Some((at + n - 1) % n)),
            (KeyCode::Down, _) if n > 0 => self.list.select(Some((at + 1) % n)),
            (KeyCode::Left, _) => self.up(),
            (KeyCode::Backspace, _) if self.filter.is_empty() => self.up(),
            (KeyCode::Backspace, _) => {
                self.filter.pop();
                self.list.select(Some(0));
            }
            (KeyCode::Char(' '), Some((name, _))) | (KeyCode::Enter, Some((name, true))) => self.choose(&name),
            (KeyCode::Right | KeyCode::Enter, Some((name, _))) => {
                self.dir.push(name);
                self.load();
            }
            (KeyCode::Char(c), _) if c != ' ' => {
                self.filter.push(c);
                self.list.select(Some(0));
            }
            _ => {}
        }
        Reply::Stay
    }

    fn domain_key(&mut self, code: KeyCode) -> Reply {
        let n = ENDINGS.len();
        match code {
            KeyCode::Esc => {
                self.error.clear();
                self.step = Step::Folder;
            }
            KeyCode::Tab | KeyCode::Right => self.ending = (self.ending + 1) % n,
            KeyCode::BackTab | KeyCode::Left => self.ending = (self.ending + n - 1) % n,
            KeyCode::Backspace => {
                self.name.pop();
                self.error.clear();
            }
            KeyCode::Char(c) if c.is_ascii_alphanumeric() || c == '-' || c == '.' => {
                self.name.push(c.to_ascii_lowercase());
                self.error.clear();
            }
            KeyCode::Enter => match vhost::check_new(&self.path, &self.domain()) {
                Err(e) => self.error = format!("{e:#}"),
                Ok(true) if privilege::wants_password() => {
                    self.error.clear();
                    self.step = Step::Password;
                }
                Ok(_) => return Reply::Submit,
            },
            _ => {}
        }
        Reply::Stay
    }

    fn password_key(&mut self, code: KeyCode) -> Reply {
        match code {
            KeyCode::Esc => {
                self.password.clear();
                self.error.clear();
                self.step = Step::Domain;
            }
            KeyCode::Backspace => {
                self.password.pop();
            }
            KeyCode::Char(c) => {
                self.error.clear();
                self.password.push(c);
            }
            KeyCode::Enter if !self.password.is_empty() => return Reply::Submit,
            _ => {}
        }
        Reply::Stay
    }

    pub fn draw(&mut self, f: &mut Frame, cfg: &Config) {
        let height = if self.step == Step::Folder { 22 } else { 10 };
        let screen = f.area();
        let [col] = Layout::horizontal([Constraint::Max(76)]).flex(Flex::Center).areas(screen);
        let [area] = Layout::vertical([Constraint::Max(height)]).flex(Flex::Center).areas(col);
        f.render_widget(Clear, area);
        let title = match self.step {
            Step::Folder => " Add site: choose a folder ",
            Step::Domain => " Add site: choose an address ",
            Step::Password => " Add site: your password ",
        };
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().cyan())
            .title(title.bold())
            .padding(Padding::horizontal(1));
        let inner = block.inner(area);
        f.render_widget(block, area);
        let [body, error, keys] =
            Layout::vertical([Constraint::Min(1), Constraint::Length(2), Constraint::Length(1)]).areas(inner);
        f.render_widget(Paragraph::new(self.error.as_str()).red().wrap(Default::default()), error);
        match self.step {
            Step::Folder => self.draw_folders(f, body),
            Step::Domain => self.draw_domain(f, body, cfg),
            Step::Password => self.draw_password(f, body),
        }
        let hints: &[(&str, &str)] = match self.step {
            Step::Folder => &[("enter", "open or pick"), ("space", "pick"), ("←", "back"), ("type", "filter"), ("esc", "close")],
            Step::Domain => &[("enter", "add"), ("tab", "change ending"), ("esc", "back")],
            Step::Password => &[("enter", "continue"), ("esc", "back")],
        };
        let mut line = vec![];
        for (k, d) in hints {
            line.push(k.cyan().bold());
            line.push(format!(" {d}  ").dark_gray());
        }
        f.render_widget(Line::from(line), keys);
    }

    fn draw_folders(&mut self, f: &mut Frame, area: Rect) {
        let [head, rows] = Layout::vertical([Constraint::Length(2), Constraint::Min(1)]).areas(area);
        let mut top = vec![paths::pretty(&self.dir).bold()];
        if !self.filter.is_empty() {
            top.push(format!("   filter: {}█", self.filter).cyan());
        }
        f.render_widget(Line::from(top), head);
        let items: Vec<Line> = self
            .shown()
            .iter()
            .map(|d| {
                let mut l: Vec<Span> = vec![format!("{:<38} ", d.name).into()];
                match d.kind {
                    Some(k) => l.push(format!("{k:<10}").green()),
                    None => l.push(format!("{:<10}", "").into()),
                }
                if let Some(s) = &d.site {
                    l.push(s.clone().dark_gray());
                }
                l.into()
            })
            .collect();
        if items.is_empty() {
            f.render_widget("No folders here".dark_gray(), rows);
            return;
        }
        let list = List::new(items).highlight_symbol("❯ ").highlight_style(Style::new().bold().reversed());
        f.render_stateful_widget(list, rows, &mut self.list);
    }

    fn draw_domain(&self, f: &mut Frame, area: Rect, cfg: &Config) {
        let custom = self.name.contains('.');
        let mut endings = vec!["Ending   ".dark_gray()];
        for (i, (e, _)) in ENDINGS.iter().enumerate() {
            let s = format!(" .{e} ");
            endings.push(if i == self.ending && !custom { s.black().on_cyan() } else { s.dark_gray() });
        }
        let ending = if custom { String::new() } else { format!(".{}", ENDINGS[self.ending].0) };
        let hint = if custom { "Using the address you typed" } else { ENDINGS[self.ending].1 };
        let url = service::site_url(cfg, &self.domain());
        let port = url.rsplit_once(':').filter(|(_, p)| p.parse::<u16>().is_ok());
        let port = port.map(|(_, p)| format!(":{p}")).unwrap_or_default();
        let text: Vec<Line> = vec![
            vec!["Folder   ".dark_gray(), paths::pretty(&self.path).into()].into(),
            vec!["Address  ".dark_gray(), "http://".into(), self.name.clone().bold(), "█".cyan(), ending.into(), port.into()].into(),
            endings.into(),
            vec!["         ".into(), hint.dark_gray()].into(),
        ];
        f.render_widget(Paragraph::new(text), area);
    }

    fn draw_password(&self, f: &mut Frame, area: Rect) {
        let input = if self.checking {
            "Checking…".cyan()
        } else {
            format!("{}█", "•".repeat(self.password.chars().count().min(50))).into()
        };
        let text: Vec<Line> = vec![
            format!("Needed once to add {} to /etc/hosts.", self.domain()).into(),
            "It goes to sudo and is not saved.".dark_gray().into(),
            "".into(),
            vec!["Password  ".dark_gray(), input].into(),
        ];
        f.render_widget(Paragraph::new(text), area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(f: &mut Form, code: KeyCode) -> Reply {
        f.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("My Shop_v2"), "my-shop-v2");
        assert_eq!(slug("--api--"), "api");
        assert_eq!(slug("कखग"), "");
    }

    #[test]
    fn browsing_to_a_domain() {
        let d = std::env::temp_dir().join(format!("linugon-form-{}", std::process::id()));
        std::fs::create_dir_all(d.join("code/My Shop/public")).unwrap();
        std::fs::create_dir_all(d.join("code/assets")).unwrap();
        std::fs::write(d.join("code/My Shop/artisan"), "").unwrap();
        let mut f = Form::at(d.clone());
        press(&mut f, KeyCode::Enter);
        assert!(f.dir.ends_with("code"));
        assert_eq!(f.shown()[0].kind, Some("Laravel"));
        press(&mut f, KeyCode::Left);
        assert_eq!(f.dir, d);
        press(&mut f, KeyCode::Right);
        for c in "shop".chars() {
            press(&mut f, KeyCode::Char(c));
        }
        assert_eq!(f.shown().len(), 1);
        press(&mut f, KeyCode::Enter);
        assert_eq!(f.domain(), "my-shop.test");
        press(&mut f, KeyCode::Tab);
        assert_eq!(f.domain(), "my-shop.localhost");
        for c in ".dev.test".chars() {
            press(&mut f, KeyCode::Char(c));
        }
        assert_eq!(f.domain(), "my-shop.dev.test");
        assert_eq!(press(&mut f, KeyCode::Esc), Reply::Stay);
        std::fs::remove_dir_all(d).unwrap();
    }
}
