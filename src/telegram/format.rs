#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reply {
    Text,
    Voice,
    Circle,
}

#[derive(Default)]
pub struct Request {
    pub format: Option<Reply>,
    pub avoid_voice: bool,
    pub appearance: Option<openanimates::Action>,
    pub preview: bool,
}
fn medium(word: &str) -> Option<Reply> {
    match word {
        "кружок"
        | "кружочек"
        | "кружком"
        | "кружочком"
        | "кружке"
        | "видеокружок"
        | "видеокружочек"
        | "видеокружком"
        | "видеосообщение" => Some(Reply::Circle),
        "голосом" | "голосовое" | "голосовым" | "голосовуху" => {
            Some(Reply::Voice)
        }
        "текст" | "текстом" | "текстовое" | "текстовым" | "тексте" | "письменно" => {
            Some(Reply::Text)
        }
        _ => None,
    }
}
fn command(w: &str) -> bool {
    matches!(
        w,
        "ответь"
            | "ответить"
            | "отвечай"
            | "запиши"
            | "записать"
            | "записывай"
            | "отправь"
            | "отправить"
            | "отправляй"
            | "пришли"
            | "прислать"
            | "присылай"
            | "скинь"
            | "скинуть"
            | "скажи"
            | "расскажи"
            | "напиши"
            | "покажи"
    )
}
/// Only an unquoted directive changes delivery. A contrast may omit the repeated verb.
#[cfg(test)]
pub fn parse(text: &str) -> Request {
    parse_for(&openanimates::Companion::default(), text)
}
pub fn parse_for(state: &openanimates::Companion, text: &str) -> Request {
    let mut clean = String::new();
    let mut closing = None;
    for c in text.chars() {
        if let Some(end) = closing {
            if c == end {
                closing = None;
                clean.push_str(" «» ");
            }
            continue;
        }
        closing = match c {
            '«' => Some('»'),
            '“' | '„' => Some('”'),
            '"' => Some('"'),
            _ => None,
        };
        if closing.is_none() {
            clean.push(c);
        }
    }
    let clean = clean.to_lowercase().replace('ё', "е");
    let clean = state.wardrobe.unaddress(&clean);
    let mut result = Request::default();
    let mut rejected = false;
    let mut detail = false;
    for (index, clause) in clean
        .split([',', ';', '.', ':', '!', '?'])
        .flat_map(|s| s.split(" и "))
        .filter(|s| !s.trim().is_empty())
        .enumerate()
    {
        let tokens: Vec<_> = clause.split_whitespace().collect();
        let mut words = tokens.as_slice();
        if let Some(
            action @ (openanimates::Action::Wear(_)
            | openanimates::Action::Color(_)
            | openanimates::Action::Pose(_)),
        ) = state.action_for(clause.trim()).ok().flatten()
        {
            // Do not turn a reported or negated clause into an avatar-specific command.
            if index > 0 && (result.format.is_none() || detail)
                && state.wardrobe.exact_command(clause.trim()).is_some()
            {
                detail = true;
                continue;
            }
            result.appearance = Some(action);
            continue;
        }
        let contrast = rejected && matches!(words.first(), Some(&("а" | "лучше" | "только")));
        let terse = matches!(words.first(), Some(&("лучше" | "только")));
        while matches!(
            words.first(),
            Some(
                &("пожалуйста"
                    | "только"
                    | "а"
                    | "но"
                    | "ты"
                    | "можешь"
                    | "можно"
                    | "лучше")
            )
        ) {
            words = &words[1..];
        }
        if words.is_empty() {
            continue;
        }
        let mut negative = words.first() == Some(&"не");
        if negative {
            words = &words[1..];
        }
        if words.first().is_some_and(|w| command(w)) {
            words = &words[1..];
        } else if !(negative || contrast || terse) {
            detail = true;
            continue;
        }
        while matches!(
            words.first(),
            Some(
                &("мне"
                    | "нам"
                    | "свой"
                    | "свое"
                    | "своим"
                    | "короткое"
                    | "короткий"
                    | "это"
                    | "в"
                    | "один"
                    | "одно"
                    | "твой"
                    | "ответ"
                    | "нужно"
                    | "надо")
            )
        ) {
            words = &words[1..];
        }
        if words.first() == Some(&"не") {
            negative = true;
            words = &words[1..];
        }
        let Some(kind) = words.first().and_then(|w| medium(w)) else {
            detail = true;
            continue;
        };
        if negative {
            rejected = true;
            if kind == Reply::Voice {
                result.avoid_voice = true;
            }
            if result.format == Some(kind) {
                result.format = None;
            }
        } else {
            rejected = false;
            result.format = Some(kind);
            if words[1..]
                .iter()
                .any(|w| !matches!(*w, "сообщение" | "сообщением" | "пожалуйста"))
            {
                detail = true;
            }
        }
    }
    // Combined actions are valid only alongside an explicit format request.
    if result.format.is_none() {
        result.appearance = None;
    }
    result.preview = result.appearance.is_some() && result.format == Some(Reply::Circle) && !detail;
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_outfit_commands_require_a_direct_request() {
        let catalog = serde_json::from_value(serde_json::json!({"name":"Лист","default":"park","outfits":[
            {"id":"park","name":"Парковый","commands":["соберись в поход"]}
        ]})).unwrap();
        let mut state = openanimates::Companion::default();
        state.install_wardrobe(std::sync::Arc::new(catalog), false);
        for (text, applies) in [
            ("Лист, соберись в поход и пришли кружок", true),
            ("Пришли кружок и соберись в поход", true),
            ("Не повторяй: соберись в поход и пришли кружок", false),
            ("Пришли кружок и расскажи, соберись в поход", false),
            ("Расскажи про «соберись в поход» и пришли кружок", false),
        ] {
            assert_eq!(parse_for(&state,text).appearance.is_some(),applies,"{text}");
        }
    }
    #[test]
    fn direct_requests_and_mentions_have_different_routes() {
        for (text, kind) in [
            (
                "Пришли голосовое сообщение, расскажи о поездке",
                Some(Reply::Voice),
            ),
            (
                "Ани, запиши мне кружочек и скажи привет",
                Some(Reply::Circle),
            ),
            ("Расскажи о море, только ответь голосом", Some(Reply::Voice)),
            (
                "Можешь прислать видеокружок, где ты улыбаешься?",
                Some(Reply::Circle),
            ),
            ("Ответь мне текстом, пожалуйста", Some(Reply::Text)),
            ("Не присылай голосовое сообщение", None),
            ("Как пишется слово «кружочек»?", None),
            ("Что значит «пришли голосовое»?", None),
            ("Расскажи про голосовое сообщение", None),
            ("Ответь не голосом, а текстом", Some(Reply::Text)),
            ("Не кружок, а голосовое", Some(Reply::Voice)),
        ] {
            assert_eq!(parse(text).format, kind, "{text}");
        }
        assert!(parse("Не отвечай голосом").avoid_voice);
        assert!(parse("Надень кимоно и пришли кружочек").preview);
        let spoken = parse("Надень кимоно, пришли кружок и расскажи о цвете");
        assert!(spoken.appearance.is_some() && !spoken.preview);
    }
}
