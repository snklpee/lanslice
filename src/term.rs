//! Tiny terminal styling helper. Colours are only emitted on a terminal and
//! are disabled by `NO_COLOR`.

use std::io::IsTerminal;

#[derive(Debug, Clone, Copy)]
pub struct Term {
    color: bool,
}

impl Term {
    pub fn stdout() -> Self {
        let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        Self { color }
    }

    pub fn with_color(color: bool) -> Self {
        Self { color }
    }

    fn paint(&self, code: &str, text: &str) -> String {
        if self.color {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    pub fn bold(&self, text: &str) -> String {
        self.paint("1", text)
    }

    pub fn dim(&self, text: &str) -> String {
        self.paint("2", text)
    }

    pub fn orange(&self, text: &str) -> String {
        self.paint("38;5;202", text)
    }

    pub fn green(&self, text: &str) -> String {
        self.paint("38;5;35", text)
    }

    pub fn red(&self, text: &str) -> String {
        self.paint("38;5;160", text)
    }

    pub fn yellow(&self, text: &str) -> String {
        self.paint("38;5;178", text)
    }

    pub fn cyan(&self, text: &str) -> String {
        self.paint("38;5;37", text)
    }

    pub fn bold_orange(&self, text: &str) -> String {
        self.paint("1;38;5;202", text)
    }

    pub fn bold_yellow(&self, text: &str) -> String {
        self.paint("1;38;5;178", text)
    }
}
