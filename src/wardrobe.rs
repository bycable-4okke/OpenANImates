use crate::{Action, Companion, Outfit, Target, Zone};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "chat", derive(serde::Serialize, serde::Deserialize))]
pub struct Entry {
    pub id: String,
    pub name: String,
    #[cfg_attr(feature = "chat", serde(default))]
    pub aliases: Vec<String>,
    #[cfg_attr(
        feature = "chat",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub commands: Vec<String>,
    pub asset: Option<PathBuf>,
    #[cfg_attr(
        feature = "chat",
        serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")
    )]
    pub hair_assets: std::collections::BTreeMap<String, PathBuf>,
    pub hairstyle: Option<String>,
    #[cfg_attr(feature = "chat", serde(default))]
    pub hem: Vec<Zone>,
    #[cfg_attr(feature = "chat", serde(default))]
    pub stockings: bool,
    #[cfg_attr(feature = "chat", serde(default))]
    pub censor: bool,
}
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "chat", derive(serde::Serialize, serde::Deserialize))]
pub struct Wardrobe {
    pub name: String,
    #[cfg_attr(feature = "chat", serde(default))]
    pub aliases: Vec<String>,
    pub default: String,
    pub outfits: Vec<Entry>,
}
pub fn norm(s: &str) -> String {
    s.to_lowercase()
        .replace('ё', "е")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
impl Wardrobe {
    pub fn preset(ani: bool) -> Self {
        let mut outfits = vec![];
        for (id, name, hair, dress) in if ani {
            vec![
                ("outfit_00", "Базовый костюм", None, false),
                ("outfit_01", "Готическое платье", Some("twin_tails"), true),
                ("outfit_02", "Чёрное кружево", Some("twin_tails"), true),
                ("outfit_03", "Белый топ", Some("ponytail"), false),
                ("outfit_04", "Кимоно", Some("bun"), false),
            ]
        } else {
            vec![("default", "Базовый образ", Some("default"), false)]
        } {
            outfits.push(Entry {
                id: id.into(),
                name: name.into(),
                hairstyle: hair.map(str::to_owned),
                aliases: vec![],
                commands: vec![],
                asset: None,
                hair_assets: Default::default(),
                hem: if dress {
                    vec![Zone::Left, Zone::Center, Zone::Right]
                } else {
                    vec![]
                },
                stockings: dress,
                censor: ani && id == "outfit_00",
            });
        }
        Self {
            name: if ani { "Ани" } else { "Компаньон" }.into(),
            aliases: vec![],
            default: if ani { "outfit_01" } else { "default" }.into(),
            outfits,
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty()
            || self.outfits.is_empty()
            || self.outfits.len() > 256
            || !self.outfits.iter().any(|o| o.id == self.default)
        {
            return Err("Проверьте имя, список нарядов (1–256) и default гардероба".into());
        }
        let mut seen = std::collections::HashMap::new();
        for (index, o) in self.outfits.iter().enumerate() {
            if o.id.is_empty()
                || o.id.len() > 128
                || !o
                    .id
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
                || o.hairstyle.as_ref().is_some_and(|s| s.trim().is_empty())
            {
                return Err("Некорректный ID наряда или причёски".into());
            }
            for s in [&o.id, &o.name].into_iter().chain(&o.aliases) {
                let key = norm(s);
                if key.is_empty() || seen.insert(key, index).is_some_and(|old| old != index) {
                    return Err(format!("Пустое или неоднозначное имя наряда: {s}"));
                }
            }
        }
        let mut commands = std::collections::HashMap::new();
        for (index, o) in self.outfits.iter().enumerate() {
            for phrase in &o.commands {
                let key = self.command_key(phrase);
                if key.is_empty() || quoted(phrase) {
                    return Err("Пустая или цитируемая команда наряда".into());
                }
                let conflicts = |owner: &usize| *owner != index;
                if commands
                    .insert(key.clone(), index)
                    .as_ref()
                    .is_some_and(conflicts)
                    || seen.get(&key).is_some_and(conflicts)
                    || garment_name(&key)
                        .and_then(|name| seen.get(&name))
                        .is_some_and(conflicts)
                {
                    return Err(format!("Неоднозначная команда наряда: {phrase}"));
                }
            }
        }
        Ok(())
    }
    fn command_key(&self, phrase: &str) -> String {
        let normalized = norm(phrase);
        self.unaddress(&normalized)
            .trim_end_matches(['.', ',', '!', '?', '…', ' '])
            .split([',', ' '])
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
    pub fn exact_command(&self, phrase: &str) -> Option<usize> {
        if quoted(phrase) || self.outfits.iter().all(|o| o.commands.is_empty()) {
            return None;
        }
        let key = self.command_key(phrase);
        self.outfits
            .iter()
            .position(|o| o.commands.iter().any(|c| self.command_key(c) == key))
    }
    pub fn unaddress<'a>(&self, text: &'a str) -> &'a str {
        for name in [&self.name].into_iter().chain(&self.aliases) {
            let n = norm(name);
            if let Some(rest) = text.strip_prefix(&n).filter(|s| s.starts_with([',', ' '])) {
                return rest.trim_start_matches([',', ' ']);
            }
        }
        text
    }
}
fn quoted(phrase: &str) -> bool {
    phrase.contains(['«', '»', '"', '“', '”', '„', '‘', '’', '\''])
}
fn garment_name(raw: &str) -> Option<String> {
    let words = raw
        .split([',', ' '])
        .filter(|s| !s.is_empty() && *s != "пожалуйста")
        .collect::<Vec<_>>();
    let words = words.strip_suffix(&["если", "хочешь"]).unwrap_or(&words);
    let name = match words {
        ["надень" | "наденьте" | "одень", tail @ ..]
        | ["можешь", "надеть", tail @ ..]
        | ["смени", "наряд", "на", tail @ ..]
        | ["переоденься" | "переоденьтесь", "в", tail @ ..]
        | ["аутфит" | "outfit", tail @ ..] => tail,
        _ => return None,
    };
    Some(
        name.strip_prefix(&["аутфит"])
            .or_else(|| name.strip_prefix(&["outfit"]))
            .unwrap_or(name)
            .join(" "),
    )
}
impl Companion {
    pub fn entry_at(&self, i: usize) -> Option<Outfit> {
        self.wardrobe.outfits.get(i)?;
        Some(if self.legacy {
            *Outfit::ALL.get(i)?
        } else {
            Outfit::Custom(i as u16)
        })
    }
    pub fn entry(&self, o: Outfit) -> Option<&Entry> {
        let i = match o {
            Outfit::Custom(i) if !self.legacy => i as usize,
            _ if self.legacy => Outfit::ALL.iter().position(|v| *v == o)?,
            _ => return None,
        };
        self.wardrobe.outfits.get(i)
    }
    pub fn outfit_id(&self) -> &str {
        self.entry(self.outfit).map_or("", |v| v.id.as_str())
    }
    pub fn select(&self, input: &str) -> Option<Outfit> {
        if self.legacy {
            if let Some(o) = Outfit::parse(input) {
                return Some(o);
            }
        }
        let key = norm(input);
        self.wardrobe
            .outfits
            .iter()
            .position(|e| {
                [&e.id, &e.name]
                    .into_iter()
                    .chain(&e.aliases)
                    .any(|s| norm(s) == key)
            })
            .and_then(|i| self.entry_at(i))
    }
    pub fn has_hem(&self) -> bool {
        self.runtime_hem || self.entry(self.outfit).is_some_and(|e| !e.hem.is_empty())
    }
    pub fn has_stockings(&self) -> bool {
        self.runtime_stockings || self.entry(self.outfit).is_some_and(|e| e.stockings)
    }
    pub fn censor(&self) -> bool {
        !self.hide_censor_bars && self.entry(self.outfit).is_some_and(|e| e.censor)
    }
    pub fn can_lift(&self, z: Zone) -> bool {
        self.runtime_hem || self.entry(self.outfit).is_some_and(|e| e.hem.contains(&z))
    }
    pub fn permits_target(&self, t: Target) -> bool {
        match t {
            Target::Hem(k) if k < 24 => self.can_lift(match k {
                0..=2 | 21..=23 => Zone::Right,
                9..=14 => Zone::Left,
                _ => Zone::Center,
            }),
            Target::Hem(_) => false,
            Target::Stocking { .. } => self.has_stockings(),
            _ => true,
        }
    }
    pub fn outfit_phrase(&self, phrase: &str) -> Result<Option<Outfit>, &'static str> {
        if quoted(phrase) {
            return Ok(None);
        }
        if let Some(i) = self.wardrobe.exact_command(phrase) {
            return Ok(self.entry_at(i));
        }
        let text = norm(phrase);
        let raw = self
            .wardrobe
            .unaddress(&text)
            .trim_end_matches(['.', '!', '?', ',']);
        if self.legacy {
            if let Some(o) = crate::resolve_outfit(raw) {
                return Ok(Some(o));
            }
        }
        let Some(name) = garment_name(raw) else {
            return Ok(self
                .wardrobe
                .outfits
                .iter()
                .position(|e| norm(&e.id) == raw)
                .and_then(|i| self.entry_at(i)));
        };
        self.select(&name)
            .map(Some)
            .ok_or("Наряд отсутствует в гардеробе")
    }
    pub fn action_for(&self, phrase: &str) -> Result<Option<Action>, &'static str> {
        if let Some(o) = self.outfit_phrase(phrase)? {
            return Ok(Some(Action::Wear(o)));
        }
        let text = norm(phrase);
        let cmd = self.wardrobe.unaddress(&text);
        let action = crate::actions::other_action(cmd);
        if action.is_none()
            && ["подними подол", "приподними подол", "возьми подол"]
                .iter()
                .any(|s| cmd.starts_with(s))
        {
            return Err("Неизвестный край подола");
        }
        Ok(action)
    }
    pub fn install_wardrobe(&mut self, catalog: impl Into<std::sync::Arc<Wardrobe>>, legacy: bool) {
        let catalog = catalog.into();
        let default = catalog.default.clone();
        self.wardrobe = catalog;
        self.legacy = legacy;
        self.set_hairstyle("default".into());
        let outfit = self.select(&default).expect("validated wardrobe default");
        self.set_outfit(outfit);
    }
}
