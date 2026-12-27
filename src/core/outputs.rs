pub struct DisplayInfo {
    pub name: String,
    pub modes: Vec<String>,
    pub current: String,
}

#[derive(Default)]
pub struct Outputs {
    pub sleep_inhibitor: Option<zbus::zvariant::OwnedFd>,
    pub displays: Vec<DisplayInfo>,
    pub displays_changed: bool,
    pub night_in_gamma: bool,
    pub castable: bool,
}
