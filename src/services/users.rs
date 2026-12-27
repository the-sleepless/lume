use std::fs;

#[derive(Clone, PartialEq, Debug)]
pub struct User {
    pub name: String,
    pub full: String,
}

impl User {
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_string(),
            full: name.to_string(),
        }
    }
}

fn parse(passwd: &str) -> Vec<User> {
    passwd
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            let [name, _, uid, _, gecos, _, shell] = fields[..] else {
                return None;
            };
            let uid: u32 = uid.parse().ok()?;
            let person = (1000..60000).contains(&uid)
                && !shell.ends_with("nologin")
                && !shell.ends_with("false");
            let full = gecos.split(',').next().filter(|full| !full.is_empty());
            person.then(|| User {
                name: name.to_string(),
                full: full.unwrap_or(name).to_string(),
            })
        })
        .collect()
}

pub fn list() -> Vec<User> {
    parse(&fs::read_to_string("/etc/passwd").unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_people_are_listed() {
        let users = parse(
            "root:x:0:0::/root:/bin/bash\n\
             ana:x:1000:1000:Ana Lima,,,:/home/ana:/bin/zsh\n\
             bia:x:1001:1001::/home/bia:/bin/bash\n\
             svc:x:1002:1002::/:/usr/bin/nologin\n",
        );
        let names: Vec<(&str, &str)> = users
            .iter()
            .map(|u| (u.name.as_str(), u.full.as_str()))
            .collect();
        assert_eq!(names, [("ana", "Ana Lima"), ("bia", "bia")]);
    }
}
