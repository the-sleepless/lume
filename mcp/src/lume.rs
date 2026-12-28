//! The connection to the desktop. Opened when first needed, and again after it
//! was cut, which asks the user again.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
};

use serde_json::{Value, json};

const OFF: &str = "The server is off. Only the user can turn it on, in Settings > Developer of \
                   Lume.";

#[derive(Default)]
pub struct Lume {
    stream: Option<BufReader<UnixStream>>,
}

impl Lume {
    pub fn ask(&mut self, tool: &str, arguments: &Value) -> Result<Value, String> {
        if self.stream.is_none() {
            let folder = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
            let path = PathBuf::from(folder).join("lume-mcp.sock");
            let stream = UnixStream::connect(path).map_err(|_| OFF)?;
            self.stream = Some(BufReader::new(stream));
        }
        let answer = self.exchange(tool, arguments);
        if answer.is_none() {
            self.stream = None;
        }
        let mut answer = answer.ok_or(
            "The user or Lume cut the connection. Do not connect again without being asked to.",
        )?;
        match answer.get("error").and_then(Value::as_str) {
            Some(error) => Err(error.to_string()),
            None => Ok(answer["ok"].take()),
        }
    }

    fn exchange(&mut self, tool: &str, arguments: &Value) -> Option<Value> {
        let stream = self.stream.as_mut()?;
        let request = json!({ "tool": tool, "arguments": arguments });
        writeln!(stream.get_mut(), "{request}").ok()?;
        let mut line = String::new();
        if stream.read_line(&mut line).ok()? == 0 {
            return None;
        }
        serde_json::from_str(&line).ok()
    }
}
