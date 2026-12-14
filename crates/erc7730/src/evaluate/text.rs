use std::fmt::{self, Write};

use super::Failure;

/// Share one budget across every string of a presentation, including nested
/// calls. Create a fresh budget when rebuilding with different metadata.
/// Pass formatting arguments directly so even large byte fields stream into
/// the bound. On error discard the affected presentation, never truncate it.
pub struct TextBudget {
    remaining: usize,
}

impl Default for TextBudget {
    fn default() -> Self {
        Self {
            remaining: 64 * 1024,
        }
    }
}

impl TextBudget {
    /// Reserve presentation text provided by a consumer's own formatter.
    pub fn charge(&mut self, bytes: usize) -> Result<(), Failure> {
        self.remaining = self.remaining.checked_sub(bytes).ok_or(Failure::Text)?;
        Ok(())
    }

    pub fn write(&mut self, args: fmt::Arguments<'_>) -> Result<String, Failure> {
        let mut writer = Writer {
            budget: self,
            text: String::new(),
        };
        writer.write_fmt(args).map_err(|_| Failure::Text)?;
        Ok(writer.text)
    }
}

struct Writer<'a> {
    budget: &'a mut TextBudget,
    text: String,
}

impl Write for Writer<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.budget.charge(text.len()).map_err(|_| fmt::Error)?;
        self.text.push_str(text);
        Ok(())
    }
}
