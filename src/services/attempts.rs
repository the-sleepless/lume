use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub const TRIES: u32 = 5;
const FIRST: u64 = 60;
const LONGEST: u64 = 60 * 60;
const FILE_LIMIT: u64 = 4096;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Record {
    failures: u32,
    level: u32,
    until: u64,
}

fn duration(level: u32) -> u64 {
    (FIRST << level.min(6)).min(LONGEST)
}

impl Record {
    pub fn wait(&self, now: u64) -> u64 {
        match self.level.checked_sub(1) {
            Some(level) => self.until.saturating_sub(now).min(duration(level)),
            None => 0,
        }
    }

    pub fn left(&self) -> u32 {
        TRIES.saturating_sub(self.failures)
    }

    fn fail(&mut self, now: u64) {
        self.failures += 1;
        if self.failures >= TRIES {
            self.failures = 0;
            self.until = now + duration(self.level);
            self.level = self.level.saturating_add(1);
        }
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[derive(Default)]
pub struct Attempts {
    path: Option<PathBuf>,
    records: HashMap<String, Record>,
}

impl Attempts {
    pub fn load(path: PathBuf) -> Self {
        let mut text = String::new();
        let plain = fs::symlink_metadata(&path).is_ok_and(|data| data.is_file());
        if plain
            && let Ok(file) = File::open(&path)
            && let Err(error) = file.take(FILE_LIMIT).read_to_string(&mut text)
        {
            eprintln!("login attempts: {error}");
        }
        let records = text
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let user = fields.next()?.to_string();
                let record = Record {
                    failures: fields.next()?.parse().ok()?,
                    level: fields.next()?.parse().ok()?,
                    until: fields.next()?.parse().ok()?,
                };
                Some((user, record))
            })
            .collect();
        Self {
            path: Some(path),
            records,
        }
    }

    pub fn record(&self, user: &str) -> Record {
        self.records.get(user).copied().unwrap_or_default()
    }

    pub fn fail(&mut self, user: &str, now: u64) -> Record {
        let record = self.records.entry(user.to_string()).or_default();
        record.fail(now);
        let record = *record;
        self.save();
        record
    }

    pub fn succeed(&mut self, user: &str) {
        if self.records.remove(user).is_some() {
            self.save();
        }
    }

    fn save(&self) {
        if let Some(path) = &self.path
            && let Err(error) = self.write(path)
        {
            eprintln!("login attempts are not saved: {error}");
        }
    }

    fn write(&self, path: &PathBuf) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        let temporary = path.with_extension("new");
        let _ = fs::remove_file(&temporary);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        for (user, record) in &self.records {
            writeln!(
                file,
                "{user} {} {} {}",
                record.failures, record.level, record.until
            )?;
        }
        file.sync_all()?;
        fs::rename(temporary, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exhaust(attempts: &mut Attempts, now: u64) -> u64 {
        for left in (1..TRIES).rev() {
            assert_eq!(attempts.fail("ana", now).left(), left);
            assert_eq!(attempts.record("ana").wait(now), 0);
        }
        attempts.fail("ana", now).wait(now)
    }

    #[test]
    fn the_wait_doubles_up_to_an_hour_and_success_resets_it() {
        let mut attempts = Attempts::default();
        let waits: Vec<u64> = (0..8)
            .map(|round| exhaust(&mut attempts, round * 10_000))
            .collect();
        assert_eq!(waits, [60, 120, 240, 480, 960, 1920, 3600, 3600]);
        attempts.succeed("ana");
        assert_eq!(exhaust(&mut attempts, 0), 60);
    }

    #[test]
    fn a_clock_set_back_does_not_extend_the_wait() {
        let mut attempts = Attempts::default();
        exhaust(&mut attempts, 1_000_000);
        assert_eq!(attempts.record("ana").wait(0), 60);
        assert_eq!(attempts.record("ana").wait(1_000_061), 0);
    }

    #[test]
    fn records_survive_a_restart() {
        let directory = std::env::temp_dir().join(format!("attempts-{}", std::process::id()));
        let path = directory.join("record");
        let mut attempts = Attempts::load(path.clone());
        attempts.fail("ana", 5);
        assert_eq!(Attempts::load(path).record("ana"), attempts.record("ana"));
        fs::remove_dir_all(directory).unwrap();
    }
}
