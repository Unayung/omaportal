//! Another computer, and the steps that it does by itself. They are shell scripts that
//! go there over SSH, so that it needs nothing of Omaportal beforehand.
use super::{
    here::Source,
    line::Line,
    linux, mac,
    terminal::{Progress, Said, converse},
};
use crate::trouble::{self, Trouble};
use anyhow::{Result, bail, ensure};
use std::{
    collections::HashMap,
    io::{self, Read},
    process::Command,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Mac,
    Linux,
}
impl System {
    fn steps(self) -> [&'static str; 2] {
        let source = include_str!("../../../../packaging/setup-source");
        match self {
            Self::Mac => [source, include_str!("../../../../packaging/mac-setup")],
            Self::Linux => [source, include_str!("../../../../packaging/linux-setup")],
        }
    }
}

/// What a step found out, line by line: `word=value`.
pub type Facts = HashMap<String, String>;

pub struct Computer<'s> {
    pub name: String,
    pub source: &'s Source,
    system: System,
    /// None for the computer that this runs on.
    line: Option<Line>,
    /// Where its app is, unless that is the usual place.
    apps: Option<String>,
    known: Facts,
}

fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// A step as the other computer's bash gets it. What follows on standard input
/// belongs to the step.
fn script(system: System, step: &[&str], env: &[(&str, &str)]) -> String {
    let exports = env
        .iter()
        .map(|(key, value)| format!("export {key}={}\n", quoted(value)));
    let words: Vec<_> = step.iter().map(|word| quoted(word)).collect();
    let (exports, words) = (exports.collect::<String>(), words.join(" "));
    let [source, steps] = system.steps();
    format!("{exports}omaportal_step() {{\n{source}\n{steps}\n}}\nomaportal_step {words}; exit\n")
}

pub fn facts(text: &str) -> Facts {
    let facts = text.lines().filter_map(|line| line.split_once('='));
    facts
        .map(|(word, value)| (word.to_owned(), value.trim().to_owned()))
        .collect()
}

/// The numbers of a version, to compare them.
pub fn numbers(version: &str) -> Vec<u64> {
    let numbers = version.split(|c: char| !c.is_ascii_digit());
    numbers.filter_map(|number| number.parse().ok()).collect()
}

impl<'s> Computer<'s> {
    pub fn meet(line: Line, source: &'s Source) -> Result<Self> {
        let name = trouble::name(&line.host).to_owned();
        let said = line.run("uname -s", io::empty(), |_| {})?;
        if let (255, Some(trouble)) = (
            said.status.code().unwrap_or_default(),
            Trouble::ssh(&line.host, Some(255), &said.lines.join("\n")),
        ) {
            bail!(trouble);
        }
        let system = match said.text().trim() {
            "Darwin" => System::Mac,
            "Linux" => System::Linux,
            _ => bail!("{name} runs neither macOS nor Linux."),
        };
        Self {
            name,
            source,
            system,
            line: Some(line),
            apps: None,
            known: Facts::new(),
        }
        .probed()
    }

    /// The one that this runs on, for what it does like any other.
    pub fn here(source: &'s Source) -> Result<Self> {
        let system = if cfg!(target_os = "macos") {
            System::Mac
        } else {
            System::Linux
        };
        let name = "This computer".to_owned();
        let apps = source
            .folder
            .ancestors()
            .nth(3)
            .map(|apps| apps.to_string_lossy().into_owned());
        Self {
            name,
            source,
            system,
            line: None,
            apps,
            known: Facts::new(),
        }
        .probed()
    }

    fn probed(mut self) -> Result<Self> {
        self.known = self.facts(&["probe"])?;
        Ok(self)
    }

    /// Something that it said about itself, or nothing.
    pub fn known(&self, word: &str) -> &str {
        self.known.get(word).map_or("", String::as_str)
    }

    pub fn is(&self, system: System) -> bool {
        self.system == system
    }

    fn talk(
        &self,
        step: &[&str],
        env: &[(&str, &str)],
        data: impl Read + Send,
        heard: impl FnMut(&str),
    ) -> Result<Said> {
        let apps = self.apps.as_deref().map(|apps| ("OMAPORTAL_APP_DIR", apps));
        let env: Vec<_> = env.iter().copied().chain(apps).collect();
        let input = io::Cursor::new(script(self.system, step, &env)).chain(data);
        let said = match &self.line {
            Some(line) => line.run("/bin/bash -s", input, heard)?,
            None => converse(Command::new("/bin/bash").arg("-s"), input, heard)?,
        };
        ensure!(said.status.success(), "{}", said.reason());
        Ok(said)
    }

    pub fn run(&self, step: &[&str]) -> Result<Said> {
        self.talk(step, &[], io::empty(), |_| {})
    }

    pub fn facts(&self, step: &[&str]) -> Result<Facts> {
        Ok(facts(&self.run(step)?.text()))
    }

    /// A step that gets a file.
    pub fn give(
        &self,
        step: &[&str],
        env: &[(&str, &str)],
        data: impl Read + Send,
    ) -> Result<Facts> {
        Ok(facts(&self.talk(step, env, data, |_| {})?.text()))
    }

    /// Steps that take a while.
    pub fn work(&self, label: &str, steps: impl FnOnce(&mut Work) -> Result<()>) -> Result<()> {
        let progress = Progress::new(format!("{}: {label}", self.name))?;
        steps(&mut Work {
            computer: self,
            progress,
        })
    }

    /// Lets the user do something there that needs a terminal.
    pub fn hand_over(&self, command: &str) -> Result<bool> {
        match &self.line {
            Some(line) => line.hand_over(command),
            None => Ok(false),
        }
    }

    /// Whether it could get this version only with the help of others.
    pub fn lacks_tools(&self) -> bool {
        self.system == System::Mac && !mac::can_build(self) && !mac::has_ready_app(self)
    }

    /// Puts this version there. None if it has that one already, or keeps its own.
    pub fn install(&self, others: &[&Self], even_if_newer: bool) -> Result<Option<Facts>> {
        let (name, version) = (&self.name, &self.source.version);
        let theirs = self.known("version");
        if self.known("source") == self.source.id {
            println!("{name}: already has this version.");
            return Ok(None);
        }
        if numbers(theirs) > numbers(version) && !even_if_newer {
            println!(
                "{name}: keeps version {theirs}, which is newer than {version} here. To go back \
                 there, too, run omaportal update --others."
            );
            return Ok(None);
        }
        let result = match self.system {
            System::Mac => mac::install(self, others)?,
            System::Linux => linux::install(self)?,
        };
        if result.is_some() {
            println!("{name}: installed version {version}.");
        }
        Ok(result)
    }

    /// Everything else that it takes to open its windows. Says whether that is allowed
    /// over there by now.
    pub fn prepare(&self) -> Result<bool> {
        match self.system {
            System::Mac => mac::prepare(self),
            System::Linux => linux::prepare(self).map(|()| true),
        }
    }

    pub fn update(&self, others: &[&Self], even_if_newer: bool) -> Result<()> {
        let result = self.install(others, even_if_newer)?;
        // One that has lost its permissions needs somebody. One that kept them may lack
        // some on purpose.
        if result.is_some_and(|facts| facts.get("permissions").is_some_and(|p| p == "new")) {
            mac::allow(self)?;
        }
        Ok(())
    }
}

/// Steps with a line that shows how far they are.
pub struct Work<'c, 's> {
    computer: &'c Computer<'s>,
    progress: Progress,
}
impl Work<'_, '_> {
    pub fn step(&mut self, step: &[&str], data: impl Read + Send) -> Result<Said> {
        let progress = &mut self.progress;
        self.computer
            .talk(step, &[], data, |line| progress.line(line))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_get_their_words_and_files() -> Result<()> {
        let text = script(System::Linux, &["fail", "it's $HOME"], &[("WORD", "a 'b'")]);
        assert!(text.starts_with("export WORD='a '\\''b'\\'''\nomaportal_step() {\n"));
        assert!(text.ends_with("}\nomaportal_step 'fail' 'it'\\''s $HOME'; exit\n"));
        for system in [System::Mac, System::Linux] {
            // Both parts are complete, and the step itself decides what comes next.
            let script = script(system, &["nonsense"], &[]);
            let said = converse(
                Command::new("/bin/bash").arg("-s"),
                script.as_bytes(),
                |_| {},
            )?;
            assert_eq!(
                (said.status.code(), said.lines.len()),
                (Some(1), 1),
                "{:?}",
                said.lines
            );
        }
        Ok(())
    }

    #[test]
    fn reads_versions() {
        assert!(numbers("0.10.0") > numbers("0.9.12"));
        assert!(numbers("26.1") > numbers("15.0"));
        assert_eq!(numbers("cargo 1.99.1 (test)"), [1, 99, 1]);
        assert!(numbers("").is_empty());
        let known = facts("a banner\nversion=0.4.0\nreason=x=y\n");
        assert_eq!(
            (known["version"].as_str(), known["reason"].as_str()),
            ("0.4.0", "x=y")
        );
    }
}
