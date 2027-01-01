use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{self, BufRead, BufReader, Write},
    process::{Child, ChildStdout, Command as ProcessCommand, Stdio},
};

pub struct Client {
    child: Child,
    output: BufReader<ChildStdout>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.child.stdin.take();
        let _ = self.child.wait();
    }
}

impl Client {
    pub fn new(target: &str) -> io::Result<Self> {
        Self::spawn(target, None)
    }

    pub fn with_token(target: &str, token: &str) -> io::Result<Self> {
        Self::spawn(target, Some(token))
    }

    fn spawn(target: &str, token: Option<&str>) -> io::Result<Self> {
        let absolute = |key| std::env::var_os(key).map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute());
        let link = absolute("XDG_DATA_HOME")
            .or_else(|| absolute("HOME").map(|h| h.join(".local/share")))
            .map(|dir| dir.join("latent-space/sdk-v1"));
        let exe = std::env::var_os("LATENT_CLIENT")
            .filter(|v| !v.is_empty())
            .or_else(|| link.filter(|p| p.is_symlink() && p.is_file()).map(|p| p.into_os_string()))
            .unwrap_or_else(|| "LatentSpace".into());
        let mut cmd = ProcessCommand::new(exe);
        cmd.arg("--sdk")
            .arg(target)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if let Some(token) = token {
            cmd.env("LATENT_TOKEN", token);
        }
        let mut child = cmd.spawn()?;
        let output = BufReader::new(child.stdout.take().unwrap());
        Ok(Self { child, output })
    }

    pub fn call(&mut self, method: &str, args: Value) -> io::Result<Value> {
        let input = self.child.stdin.as_mut().unwrap();
        writeln!(input, "{}", json!({"method":method,"args":args}))?;
        let mut line = String::new();
        if self.output.read_line(&mut line)? == 0 {
            return Err(io::Error::other("SDK session closed"));
        }
        let mut reply: Value = serde_json::from_str(&line)?;
        if let Some(error) = reply["error"].as_str() {
            return Err(io::Error::other(error.to_string()));
        }
        Ok(reply["result"].take())
    }
}
