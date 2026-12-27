use crate::i18n;
use std::{
    io::Write,
    process::{Command, Stdio},
};

pub struct Wifi {
    pub ssid: String,
    pub signal: u32,
    pub secure: bool,
    pub active: bool,
}

#[derive(Default)]
pub struct Network {
    pub devices: Vec<(String, String, String, String)>,
    pub wifi_enabled: bool,
    pub wifi: Vec<Wifi>,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct Device {
    pub address: String,
    pub name: String,
    pub connected: bool,
    pub paired: bool,
}

pub struct Bluetooth {
    pub powered: bool,
    pub devices: Vec<Device>,
}

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map_err(|error| missing(program, &error))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if message.is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        } else {
            message
        })
    }
}

fn missing(program: &str, error: &std::io::Error) -> String {
    if error.kind() != std::io::ErrorKind::NotFound {
        return format!("{program}: {error}");
    }
    let package = match program {
        "nmcli" => "NetworkManager",
        "bluetoothctl" => "BlueZ",
        other => other,
    };
    i18n::fill("{} is not installed: {} was not found", &[package, program])
}

fn fields(line: &str) -> Vec<String> {
    let mut list = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => list
                .last_mut()
                .into_iter()
                .for_each(|f| f.extend(chars.next())),
            ':' => list.push(String::new()),
            c => list.last_mut().into_iter().for_each(|f| f.push(c)),
        }
    }
    list
}

pub fn read() -> Network {
    let mut network = Network::default();
    match run(
        "nmcli",
        &["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"],
    ) {
        Ok(text) => {
            for line in text.lines() {
                if let [device, kind, state, connection] = &fields(line)[..]
                    && kind != "loopback"
                {
                    network.devices.push((
                        device.clone(),
                        kind.clone(),
                        state.clone(),
                        connection.clone(),
                    ));
                }
            }
        }
        Err(error) => network.error = Some(error),
    }
    if network.devices.iter().any(|device| device.1 == "wifi") {
        network.wifi_enabled =
            run("nmcli", &["radio", "wifi"]).is_ok_and(|text| text.trim() == "enabled");
        let list = run(
            "nmcli",
            &[
                "-t",
                "-f",
                "IN-USE,SSID,SIGNAL,SECURITY",
                "device",
                "wifi",
                "list",
            ],
        )
        .unwrap_or_default();
        for line in list.lines() {
            if let [used, ssid, signal, security] = &fields(line)[..]
                && !ssid.is_empty()
                && !network.wifi.iter().any(|w| &w.ssid == ssid)
            {
                network.wifi.push(Wifi {
                    ssid: ssid.clone(),
                    signal: signal.parse().unwrap_or(0),
                    secure: !security.is_empty() && security != "--",
                    active: used == "*",
                });
            }
        }
        network.wifi.truncate(20);
    }
    network
}

pub fn set_wifi(on: bool) -> Result<(), String> {
    run("nmcli", &["radio", "wifi", if on { "on" } else { "off" }]).map(drop)
}

pub fn set_device(device: &str, up: bool) -> Result<(), String> {
    let verb = if up { "connect" } else { "disconnect" };
    run("nmcli", &["--wait", "8", "device", verb, device]).map(drop)
}

pub fn connect(ssid: &str, password: &str) -> Result<(), String> {
    let mut command = Command::new("nmcli");
    command.args(["--wait", "15"]);
    if !password.is_empty() {
        command.arg("--ask");
    }
    let mut child = command
        .args(["device", "wifi", "connect", ssid])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    if let Some(mut input) = child.stdin.take() {
        input
            .write_all(format!("{password}\n").as_bytes())
            .map_err(|error| error.to_string())?;
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| i18n::fill("Could not connect to {}", &[ssid]))
}

pub fn bluetooth() -> Result<Bluetooth, String> {
    let show = run("bluetoothctl", &["show"])?;
    let list = |kind: &str| run("bluetoothctl", &["devices", kind]).unwrap_or_default();
    let connected = list("Connected");
    let paired = list("Paired");
    let devices = run("bluetoothctl", &["devices"])?
        .lines()
        .filter_map(|line| {
            let (address, name) = line.strip_prefix("Device ")?.split_once(' ')?;
            Some(Device {
                address: address.to_string(),
                name: name.to_string(),
                connected: connected.contains(address),
                paired: paired.contains(address),
            })
        })
        .take(40)
        .collect();
    Ok(Bluetooth {
        powered: show.contains("Powered: yes"),
        devices,
    })
}

pub fn bluetooth_scan() -> Result<(), String> {
    run("bluetoothctl", &["--timeout", "10", "scan", "on"]).map(drop)
}

pub fn bluetooth_pair(address: &str) -> Result<(), String> {
    run(
        "bluetoothctl",
        &[
            "--agent",
            "NoInputNoOutput",
            "--timeout",
            "30",
            "pair",
            address,
        ],
    )?;
    run("bluetoothctl", &["trust", address])?;
    bluetooth_connect(address, true)
}

pub fn bluetooth_forget(address: &str) -> Result<(), String> {
    run("bluetoothctl", &["remove", address]).map(drop)
}

pub fn bluetooth_power(on: bool) -> Result<(), String> {
    run("bluetoothctl", &["power", if on { "on" } else { "off" }]).map(drop)
}

pub fn bluetooth_connect(address: &str, connect: bool) -> Result<(), String> {
    let verb = if connect { "connect" } else { "disconnect" };
    run("bluetoothctl", &["--timeout", "10", verb, address]).map(drop)
}
