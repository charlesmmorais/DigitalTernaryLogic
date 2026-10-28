//! The set of chips available in a project: built-ins plus player chips.

use std::collections::HashMap;

use crate::builtins;
use crate::chip_type::ChipType;
use crate::description::ChipDescription;

/// All chip descriptions of a project, looked up by case-insensitive name.
#[derive(Clone, Debug)]
pub struct ChipLibrary {
    chips: HashMap<String, ChipDescription>,
}

fn key(name: &str) -> String {
    name.to_ascii_uppercase()
}

impl Default for ChipLibrary {
    fn default() -> Self {
        Self::with_builtins()
    }
}

impl ChipLibrary {
    /// A library holding only the built-in chips.
    pub fn with_builtins() -> ChipLibrary {
        let chips = builtins::all().into_iter().map(|c| (key(&c.name), c)).collect();
        ChipLibrary { chips }
    }

    /// Looks a chip up by name.
    pub fn get(&self, name: &str) -> Option<&ChipDescription> {
        self.chips.get(&key(name))
    }

    /// True if a chip with this name exists.
    pub fn contains(&self, name: &str) -> bool {
        self.chips.contains_key(&key(name))
    }

    /// Adds or replaces a chip.
    pub fn insert(&mut self, chip: ChipDescription) {
        self.chips.insert(key(&chip.name), chip);
    }

    /// Removes a player chip. Built-ins cannot be removed.
    pub fn remove(&mut self, name: &str) -> Option<ChipDescription> {
        match self.get(name) {
            Some(c) if c.chip_type == ChipType::Custom => self.chips.remove(&key(name)),
            _ => None,
        }
    }

    /// True if `name` is a built-in chip.
    pub fn is_builtin(&self, name: &str) -> bool {
        self.get(name).is_some_and(|c| c.chip_type != ChipType::Custom)
    }

    /// All chips, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = &ChipDescription> {
        self.chips.values()
    }

    /// True if `name` uses `target` anywhere inside it (or is `target`).
    /// Used to stop a chip from being placed inside itself.
    pub fn uses(&self, name: &str, target: &str) -> bool {
        let mut stack = vec![name.to_string()];
        let mut seen = std::collections::HashSet::new();
        while let Some(n) = stack.pop() {
            if n.eq_ignore_ascii_case(target) {
                return true;
            }
            if !seen.insert(key(&n)) {
                continue;
            }
            if let Some(c) = self.get(&n) {
                stack.extend(c.sub_chips.iter().map(|s| s.name.clone()));
            }
        }
        false
    }
}
