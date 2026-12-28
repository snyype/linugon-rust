//! Terminal checklist with lockable rows.

use anyhow::Result;
use crossterm::{cursor, event, execute, queue, style::Print, terminal};
use event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use std::io::{stdout, IsTerminal, Write};

pub struct Item {
    pub label: String,
    pub hint: String,
    pub checked: bool,
    pub locked: bool,
}

pub fn interactive() -> bool {
    std::io::stdin().is_terminal() && stdout().is_terminal()
}

struct Raw;
impl Drop for Raw {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
        let _ = execute!(stdout(), cursor::Show);
    }
}

fn draw(items: &[Item], at: usize) -> Result<()> {
    let mut o = stdout();
    let width = terminal::size().map(|s| s.0 as usize).unwrap_or(80).max(20);
    for (i, it) in items.iter().enumerate() {
        let mark = match (it.locked, it.checked) {
            (true, _) => "\x1b[33m■\x1b[0m",
            (_, true) => "\x1b[32m■\x1b[0m",
            _ => "\x1b[2m□\x1b[0m",
        };
        let arrow = if i == at { "\x1b[36m❯\x1b[0m" } else { " " };
        let bold = if i == at { "\x1b[1m" } else { "" };
        let hint: String = it.hint.chars().take(width.saturating_sub(24)).collect();
        queue!(o, terminal::Clear(terminal::ClearType::CurrentLine))?;
        queue!(o, Print(format!("  {arrow} {mark} {bold}{:<16}\x1b[0m\x1b[2m{hint}\x1b[0m\r\n", it.label)))?;
    }
    o.flush()?;
    Ok(())
}

/// Returns the checks, or None when cancelled.
pub fn pick(title: &str, mut items: Vec<Item>) -> Result<Option<Vec<bool>>> {
    println!("\n  \x1b[1m{title}\x1b[0m");
    println!("  \x1b[2m↑↓ move · space select · enter confirm · esc cancel\x1b[0m\n");
    let mut at = items.iter().position(|i| !i.locked).unwrap_or(0);
    terminal::enable_raw_mode()?;
    let _raw = Raw;
    execute!(stdout(), cursor::Hide)?;
    draw(&items, at)?;
    loop {
        let Event::Key(k) = event::read()? else { continue };
        if k.kind == KeyEventKind::Release {
            continue;
        }
        match k.code {
            KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => return Ok(None),
            KeyCode::Esc | KeyCode::Char('q') => return Ok(None),
            KeyCode::Up | KeyCode::Char('k') => at = at.checked_sub(1).unwrap_or(items.len() - 1),
            KeyCode::Down | KeyCode::Char('j') => at = (at + 1) % items.len(),
            KeyCode::Char(' ') if !items[at].locked => items[at].checked ^= true,
            KeyCode::Enter => return Ok(Some(items.iter().map(|i| i.checked).collect())),
            _ => {}
        }
        execute!(stdout(), cursor::MoveUp(items.len() as u16))?;
        draw(&items, at)?;
    }
}

pub fn confirm(question: &str, default: bool) -> Result<bool> {
    print!("  {question} {} ", if default { "[Y/n]" } else { "[y/N]" });
    stdout().flush()?;
    let mut s = String::new();
    std::io::stdin().read_line(&mut s)?;
    Ok(match s.trim().to_ascii_lowercase().as_str() {
        "" => default,
        "y" | "yes" => true,
        _ => false,
    })
}
