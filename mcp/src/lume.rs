//! The connection to the desktop. Opened when first needed, and again after it
//! was cut, which asks the user again. Several calls share it: each has a
//! number, and answers come as they are ready.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

const OFF: &str = "The server is off. Only the user can turn it on, in Settings > Developer of \
                   Lume.";
const CUT: &str =
    "The user or Lume cut the connection. Do not connect again without being asked to.";
pub const CANCELLED: &str = "It was cancelled.";

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the assistant asked for once, which may take several requests to Lume.
#[derive(Default)]
pub struct Call {
    cancelled: AtomicBool,
    /// Requests without an answer yet.
    open: Mutex<BTreeSet<u64>>,
    /// Nobody waits for it, so it may take long.
    pub background: bool,
}

impl Call {
    pub fn in_background() -> Self {
        Self {
            background: true,
            ..Self::default()
        }
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Sleeps, unless it is cancelled meanwhile.
    pub fn pause(&self, time: Duration) {
        let end = Instant::now() + time;
        while !self.cancelled()
            && let Some(left) = end.checked_duration_since(Instant::now())
        {
            thread::sleep(left.min(Duration::from_millis(50)));
        }
    }
}

struct Link {
    writer: UnixStream,
    last: u64,
    waiting: BTreeMap<u64, mpsc::Sender<Value>>,
    cut: bool,
}

#[derive(Default)]
pub struct Lume(Mutex<Option<Arc<Mutex<Link>>>>);

impl Lume {
    pub fn ask(&self, call: &Call, tool: &str, arguments: &Value) -> Result<Value, String> {
        let link = self.link()?;
        let (send, answer) = mpsc::channel();
        let number = {
            // Together, so that a cancel sees either the request or no request.
            let mut open = lock(&call.open);
            if call.cancelled() {
                return Err(CANCELLED.into());
            }
            let mut link = lock(&link);
            if link.cut {
                return Err(CUT.into());
            }
            link.last += 1;
            let number = link.last;
            let request = json!({ "id": number, "tool": tool, "arguments": arguments });
            writeln!(link.writer, "{request}").map_err(|_| CUT)?;
            link.waiting.insert(number, send);
            open.insert(number);
            number
        };
        let answer = answer.recv();
        lock(&call.open).remove(&number);
        if call.cancelled() {
            return Err(CANCELLED.into());
        }
        let mut answer = answer.map_err(|_| CUT)?;
        match answer.get("error").and_then(Value::as_str) {
            Some(error) => Err(error.to_string()),
            None => Ok(answer["ok"].take()),
        }
    }

    /// Lume stops what the call had started.
    pub fn cancel(&self, call: &Call) {
        let open = lock(&call.open);
        call.cancelled.store(true, Ordering::SeqCst);
        let Some(link) = lock(&self.0).clone() else {
            return;
        };
        let mut link = lock(&link);
        for number in open.iter() {
            // It was cut, then, and everything ended.
            let _ = writeln!(link.writer, "{}", json!({ "cancel": number }));
        }
    }

    fn link(&self) -> Result<Arc<Mutex<Link>>, String> {
        let mut kept = lock(&self.0);
        if let Some(link) = kept.as_ref().filter(|link| !lock(link).cut) {
            return Ok(link.clone());
        }
        let folder = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
        let path = PathBuf::from(folder).join("lume-mcp.sock");
        let link = connect(UnixStream::connect(path).map_err(|_| OFF)?)?;
        Ok(kept.insert(link).clone())
    }
}

fn connect(stream: UnixStream) -> Result<Arc<Mutex<Link>>, String> {
    let writer = stream.try_clone().map_err(|error| error.to_string())?;
    let link = Arc::new(Mutex::new(Link {
        writer,
        last: 0,
        waiting: BTreeMap::new(),
        cut: false,
    }));
    let reading = link.clone();
    thread::spawn(move || {
        for line in BufReader::new(stream).lines() {
            let Some(answer) = line
                .ok()
                .and_then(|line| serde_json::from_str::<Value>(&line).ok())
            else {
                break;
            };
            let mut link = lock(&reading);
            // A Lume from before an update names none, and answers in order.
            let number = answer["id"]
                .as_u64()
                .or_else(|| link.waiting.keys().next().copied());
            if let Some(waiting) = number.and_then(|number| link.waiting.remove(&number)) {
                let _ = waiting.send(answer);
            }
        }
        let mut link = lock(&reading);
        link.cut = true;
        link.waiting.clear();
    });
    Ok(link)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Arc<Lume>, UnixStream) {
        let (mine, theirs) = UnixStream::pair().unwrap();
        let lume = Lume(Mutex::new(Some(connect(mine).unwrap())));
        (Arc::new(lume), theirs)
    }

    fn read(from: &mut BufReader<UnixStream>) -> Value {
        let mut line = String::new();
        from.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    #[test]
    fn answers_find_their_calls_in_any_order() {
        let (lume, mut theirs) = pair();
        let mut requests = BufReader::new(theirs.try_clone().unwrap());
        let ask = |tool: &'static str| {
            let lume = lume.clone();
            thread::spawn(move || lume.ask(&Call::default(), tool, &json!({})))
        };
        let first = ask("a");
        assert_eq!(read(&mut requests)["id"], 1);
        let second = ask("b");
        assert_eq!(read(&mut requests)["id"], 2);
        writeln!(theirs, "{}", json!({ "id": 2, "ok": "b" })).unwrap();
        assert_eq!(second.join().unwrap().unwrap(), "b");
        writeln!(theirs, "{}", json!({ "id": 1, "error": "no" })).unwrap();
        assert_eq!(first.join().unwrap().unwrap_err(), "no");
    }

    #[test]
    fn a_cancelled_call_tells_lume_and_a_cut_ends_all() {
        let (lume, mut theirs) = pair();
        let mut requests = BufReader::new(theirs.try_clone().unwrap());
        let call = Arc::new(Call::default());
        let ask = |call: Arc<Call>| {
            let lume = lume.clone();
            thread::spawn(move || lume.ask(&call, "run", &json!({})))
        };
        let asked = ask(call.clone());
        assert_eq!(read(&mut requests)["id"], 1);
        lume.cancel(&call);
        assert_eq!(read(&mut requests)["cancel"], 1);
        writeln!(theirs, "{}", json!({ "id": 1, "error": "over" })).unwrap();
        assert_eq!(asked.join().unwrap().unwrap_err(), CANCELLED);
        assert_eq!(
            lume.ask(&call, "run", &json!({})).unwrap_err(),
            CANCELLED,
            "nothing starts after a cancel"
        );
        let asked = ask(Arc::default());
        read(&mut requests);
        drop((theirs, requests));
        assert_eq!(asked.join().unwrap().unwrap_err(), CUT);
    }
}
