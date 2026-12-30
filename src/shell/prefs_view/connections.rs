use super::*;

pub(super) fn network_rows(prefs: &Prefs) -> Vec<Row> {
    let Some(network) = &prefs.cache.network else {
        return vec![note("Searching for networks...")];
    };
    if let Some(error) = &network.error {
        return vec![
            note("Could not reach NetworkManager."),
            note(error.clone()),
            action("Try again", "", "Refresh", Act::Reload),
        ];
    }
    let mut list = vec![heading("Devices")];
    for (device, kind, state, connection) in &network.devices {
        let up = state.starts_with("connected");
        let kind = match kind.as_str() {
            "ethernet" => "Wired",
            "wifi" => "Wi-Fi",
            other => other,
        };
        let title = format!("{} ({device})", i18n::tr(kind));
        let detail = if up {
            i18n::fill("Connected: {}", &[connection])
        } else {
            "Disconnected".to_string()
        };
        list.push(if state.contains("externally") || state == "unmanaged" {
            row(
                title,
                "Managed outside NetworkManager",
                Control::Value(String::new()),
            )
        } else {
            let label = if up { "Disconnect" } else { "Connect" };
            action(title, detail, label, Act::Device(device.clone(), !up))
        });
    }
    if network.devices.iter().any(|device| device.1 == "wifi") {
        list.push(heading("Wi-Fi"));
        list.push(row(
            "Wi-Fi on",
            "",
            Control::Switch(network.wifi_enabled, Act::WifiPower(!network.wifi_enabled)),
        ));
        for (index, wifi) in network.wifi.iter().enumerate() {
            let security = i18n::tr(if wifi.secure { "secured" } else { "open" });
            let detail = i18n::fill("Signal {}%, {}", &[&wifi.signal.to_string(), security]);
            list.push(if wifi.active {
                row(
                    wifi.ssid.clone(),
                    detail,
                    Control::Value("Connected".into()),
                )
            } else {
                action(wifi.ssid.clone(), detail, "Connect", Act::Wifi(index))
            });
            if prefs.wifi.as_ref() == Some(&wifi.ssid) && wifi.secure {
                list.push(row(
                    "Password",
                    "Empty uses the saved password",
                    Control::Field(
                        prefs.password.clone(),
                        "Network password",
                        Field::Password,
                        Some(("Join", Act::WifiConnect)),
                    ),
                ));
            }
        }
    }
    list.push(action("Refresh the list", "", "Refresh", Act::Reload));
    list
}

pub(super) fn bluetooth_rows(prefs: &Prefs) -> Vec<Row> {
    match &prefs.cache.bluetooth {
        None => vec![note("Searching...")],
        Some(Err(error)) => vec![
            note("Bluetooth unavailable. Needs the bluez-utils package and the bluetooth service."),
            note(error.clone()),
            action("Try again", "", "Refresh", Act::Reload),
        ],
        Some(Ok(bluetooth)) => {
            let mut list = vec![row(
                "Bluetooth on",
                "",
                Control::Switch(bluetooth.powered, Act::BluetoothPower(!bluetooth.powered)),
            )];
            list.push(heading("Paired devices"));
            for device in bluetooth.devices.iter().filter(|device| device.paired) {
                let label = if device.connected {
                    "Disconnect"
                } else {
                    "Connect"
                };
                let act = Act::BluetoothDevice(device.address.clone(), !device.connected);
                let buttons = vec![
                    (label.to_string(), act),
                    (
                        "Forget".to_string(),
                        Act::BluetoothForget(device.address.clone()),
                    ),
                ];
                let control = Control::Buttons(buttons);
                list.push(row(device.name.clone(), device.address.clone(), control));
            }
            list.push(heading("Nearby devices"));
            list.push(action(
                "Put the device in pairing mode",
                "Devices that ask for a PIN need bluetoothctl",
                "Search",
                Act::BluetoothScan,
            ));
            for device in bluetooth.devices.iter().filter(|device| !device.paired) {
                let act = Act::BluetoothPair(device.address.clone());
                list.push(action(
                    device.name.clone(),
                    device.address.clone(),
                    "Pair",
                    act,
                ));
            }
            list.push(action("Refresh the list", "", "Refresh", Act::Reload));
            list
        }
    }
}
