#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub default_value: Option<String>,
    pub required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    pub body: String,
    pub manual: bool,
    pub variables: Vec<Variable>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub text: String,
    pub missing: Vec<String>,
}

impl Preview {
    pub fn finish(self) -> Result<String, Vec<String>> {
        if self.missing.is_empty() {
            Ok(self.text)
        } else {
            Err(self.missing)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariableChange {
    pub name: String,
    pub before: Option<Variable>,
    pub after: Option<Variable>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diff {
    pub old_body: String,
    pub new_body: String,
    pub variable_changes: Vec<VariableChange>,
}

enum Token<'a> {
    Literal(&'a str),
    Slashes(usize),
    Field { raw: &'a str, name: &'a str },
}

fn scan(body: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut cursor = 0;
    let bytes = body.as_bytes();

    while cursor < body.len() {
        let open = body[cursor..].find("{{");
        if open.is_none() {
            tokens.push(Token::Literal(&body[cursor..]));
            break;
        }
        let open = cursor + open.unwrap();

        let prefix = &body[cursor..open];
        let slash_count = prefix.bytes().rev().take_while(|&b| b == b'\\').count();
        let escaped = slash_count % 2 == 1;
        let prefix_len = prefix.len() - slash_count;
        if prefix_len > 0 {
            tokens.push(Token::Literal(&body[cursor..cursor + prefix_len]));
        }
        if slash_count / 2 > 0 {
            tokens.push(Token::Slashes(slash_count / 2));
        }

        let len = body.len();
        let mut i = open + 2;
        let mut depth: usize = 1;
        let mut nested = false;
        let mut end = None;

        while i + 1 < len {
            if bytes[i] == b'{' && bytes[i + 1] == b'{' {
                depth += 1;
                nested = true;
                i += 2;
            } else if bytes[i] == b'}' && bytes[i + 1] == b'}' {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    end = Some(i);
                    break;
                }
            } else {
                i += 1;
            }
        }

        let end = match end {
            Some(e) => e,
            None => {
                tokens.push(Token::Literal(&body[open..]));
                break;
            }
        };

        let raw = &body[open..end];
        let interior = &body[open + 2..end - 2];
        let name = interior.trim();

        let valid = !name.is_empty()
            && name.chars().enumerate().all(|(idx, ch)| {
                if idx == 0 {
                    ch.is_alphabetic() || ch == '_'
                } else {
                    ch.is_alphanumeric() || ch == '_'
                }
            });

        if !escaped && !nested && valid {
            tokens.push(Token::Field { raw, name });
        } else {
            tokens.push(Token::Literal(raw));
        }

        cursor = end;
    }

    tokens
}

impl Template {
    pub fn same_definition(&self, other: &Self) -> bool {
        self.body == other.body && self.manual == other.manual && self.fields() == other.fields()
    }
    pub fn fields(&self) -> Vec<Variable> {
        if !self.manual {
            return Vec::new();
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut result = Vec::new();
        for token in scan(&self.body) {
            if let Token::Field { name, .. } = token
                && seen.insert(name)
            {
                if let Some(var) = self.schema_lookup(name) {
                    result.push(var.clone());
                } else {
                    result.push(Variable {
                        name: name.to_owned(),
                        default_value: None,
                        required: true,
                    });
                }
            }
        }
        result
    }

    pub fn preview(&self, values: &std::collections::BTreeMap<String, String>) -> Preview {
        self.preview_marked(values, |_, _| {})
    }

    /// Offsets refer to the final UTF-8 preview. Escaped braces and literal
    /// text identical to a field value must not be styled as user input.
    pub(crate) fn preview_marked(
        &self,
        values: &std::collections::BTreeMap<String, String>,
        mut mark: impl FnMut(std::ops::Range<usize>, bool),
    ) -> Preview {
        if !self.manual {
            return Preview {
                text: self.body.clone(),
                missing: Vec::new(),
            };
        }
        let mut text = String::new();
        let mut missing_set = std::collections::BTreeSet::new();
        let mut missing_order = Vec::new();
        for token in scan(&self.body) {
            match token {
                Token::Literal(s) => text.push_str(s),
                Token::Slashes(n) => {
                    for _ in 0..n {
                        text.push('\\');
                    }
                }
                Token::Field { raw, name } => {
                    let default = self
                        .schema_lookup(name)
                        .and_then(|v| v.default_value.as_ref());
                    let value = values
                        .get(name)
                        .or(default)
                        .map(|s| s.as_str())
                        .unwrap_or("");
                    let start = text.len();
                    let missing = value.trim().is_empty()
                        && self.schema_lookup(name).map(|v| v.required).unwrap_or(true);
                    if missing {
                        text.push_str(raw);
                        if missing_set.insert(name) {
                            missing_order.push(name.to_owned());
                        }
                    } else {
                        text.push_str(value);
                    }
                    if start < text.len() {
                        mark(start..text.len(), missing);
                    }
                }
            }
        }
        Preview {
            text,
            missing: missing_order,
        }
    }

    pub fn automatic_body(&self) -> Option<&str> {
        if self.manual {
            None
        } else {
            Some(self.body.as_str())
        }
    }

    fn schema_lookup(&self, name: &str) -> Option<&Variable> {
        self.variables.iter().find(|v| v.name == name)
    }
}

impl Template {
    pub fn diff(&self, new: &Template) -> Diff {
        let old_fields = self.fields();
        let new_fields = new.fields();

        let new_lookup: std::collections::BTreeMap<&str, &Variable> =
            new_fields.iter().map(|f| (f.name.as_str(), f)).collect();

        let mut variable_changes = Vec::new();
        let mut seen = std::collections::BTreeSet::new();

        for field in &old_fields {
            if !seen.insert(field.name.clone()) {
                continue;
            }
            let before = Some(field.clone());
            let after = new_lookup.get(field.name.as_str()).map(|f| (*f).clone());
            if before != after {
                variable_changes.push(VariableChange {
                    name: field.name.clone(),
                    before,
                    after,
                });
            }
        }

        for field in &new_fields {
            if seen.contains(&field.name) {
                continue;
            }
            variable_changes.push(VariableChange {
                name: field.name.clone(),
                before: None,
                after: Some(field.clone()),
            });
        }

        Diff {
            old_body: self.body.clone(),
            new_body: new.body.clone(),
            variable_changes,
        }
    }
}
