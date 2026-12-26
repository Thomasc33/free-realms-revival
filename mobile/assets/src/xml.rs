//! Just enough XML for the client's own files (`.agr` outfits, `Resources/SKY`, effects): the start tags
//! in order, with their attributes. No entities, no text.
pub struct Tag<'a> {
    pub name: &'a str,
    /// Written `<Name ... />`: no end tag follows.
    pub empty: bool,
    attributes: Vec<(&'a str, &'a str)>,
}

impl<'a> Tag<'a> {
    pub fn get(&self, name: &str) -> Option<&'a str> {
        self.attributes.iter().find(|(key, _)| *key == name).map(|(_, value)| *value)
    }

    pub fn number(&self, name: &str) -> Option<f32> {
        self.get(name)?.trim().parse().ok().filter(|n: &f32| n.is_finite())
    }
}

/// Every start tag; an end tag comes as a name beginning with `/`. Stops at the first damage.
pub fn tags(text: &str) -> impl Iterator<Item = Tag<'_>> {
    let mut rest = text;
    std::iter::from_fn(move || {
        loop {
            rest = &rest[rest.find('<')? + 1..];
            if let Some(comment) = rest.strip_prefix("!--") {
                rest = &comment[comment.find("-->")? + 3..];
                continue;
            }
            let end = rest.find('>')?;
            let (tag, after) = (&rest[..end], &rest[end + 1..]);
            rest = after;
            if tag.starts_with(['?', '!']) {
                continue;
            }
            let split = tag.find(char::is_whitespace).unwrap_or(tag.len());
            let name = tag[..split].trim_end_matches('/');
            let mut attributes = Vec::new();
            let mut body = &tag[split..];
            while let Some((key, after)) = body.split_once('=') {
                let after = after.trim_start();
                let Some(quote) = after.chars().next().filter(|c| "\"'".contains(*c)) else { break };
                let Some((value, after)) = after[1..].split_once(quote) else { break };
                attributes.push((key.trim(), value));
                body = after;
            }
            return Some(Tag { name, empty: tag.ends_with('/'), attributes });
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_and_attributes_are_found_and_damage_ends_quietly() {
        let text = "<?xml?><!-- <No/> --><A x = \"1.5\" y='b c'/><B>text</B><C z=\"";
        let found: Vec<_> = tags(text).map(|t| (t.name, t.number("x"), t.get("y"))).collect();
        assert_eq!(found, [("A", Some(1.5), Some("b c")), ("B", None, None), ("/B", None, None)]);
    }
}
