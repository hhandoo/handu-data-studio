//! Suggested sensitive-data flags from column names.
//!
//! Only names are looked at, never the data, so a suggestion is a hint for
//! a person to accept or ignore; it is never applied on its own.

use serde::{Deserialize, Serialize};

use super::annotations::Sensitivity;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    pub column: String,
    pub sensitivity: Sensitivity,
    /// The words of the name that matched, e.g. `email`.
    pub matched: String,
}

/// Word sequences (lower case) that suggest a kind of sensitive data.
const RULES: &[(&[&str], Sensitivity)] = &[
    (&["email"], Sensitivity::Contact),
    (&["e", "mail"], Sensitivity::Contact),
    (&["phone"], Sensitivity::Contact),
    (&["mobile"], Sensitivity::Contact),
    (&["telephone"], Sensitivity::Contact),
    (&["fax"], Sensitivity::Contact),
    (&["address"], Sensitivity::Contact),
    (&["street"], Sensitivity::Contact),
    (&["postcode"], Sensitivity::Contact),
    (&["zip"], Sensitivity::Contact),
    (&["postal", "code"], Sensitivity::Contact),
    (&["first", "name"], Sensitivity::Personal),
    (&["firstname"], Sensitivity::Personal),
    (&["last", "name"], Sensitivity::Personal),
    (&["lastname"], Sensitivity::Personal),
    (&["surname"], Sensitivity::Personal),
    (&["full", "name"], Sensitivity::Personal),
    (&["birth"], Sensitivity::Personal),
    (&["birthday"], Sensitivity::Personal),
    (&["dob"], Sensitivity::Personal),
    (&["gender"], Sensitivity::Personal),
    (&["ssn"], Sensitivity::Personal),
    (&["social", "security"], Sensitivity::Personal),
    (&["national", "id"], Sensitivity::Personal),
    (&["passport"], Sensitivity::Personal),
    (&["ip", "address"], Sensitivity::Personal),
    (&["iban"], Sensitivity::Financial),
    (&["bic"], Sensitivity::Financial),
    (&["swift"], Sensitivity::Financial),
    (&["account", "number"], Sensitivity::Financial),
    (&["card", "number"], Sensitivity::Financial),
    (&["credit", "card"], Sensitivity::Financial),
    (&["cvv"], Sensitivity::Financial),
    (&["salary"], Sensitivity::Financial),
    (&["income"], Sensitivity::Financial),
    (&["tax", "id"], Sensitivity::Financial),
    (&["diagnosis"], Sensitivity::Health),
    (&["medical"], Sensitivity::Health),
    (&["health"], Sensitivity::Health),
    (&["patient"], Sensitivity::Health),
    (&["prescription"], Sensitivity::Health),
    (&["password"], Sensitivity::Secret),
    (&["passwd"], Sensitivity::Secret),
    (&["pwd"], Sensitivity::Secret),
    (&["secret"], Sensitivity::Secret),
    (&["token"], Sensitivity::Secret),
    (&["api", "key"], Sensitivity::Secret),
    (&["apikey"], Sensitivity::Secret),
    (&["private", "key"], Sensitivity::Secret),
];

/// Splits `customerEmail_2` into `customer`, `email`, `2`.
fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        cur.extend(c.to_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// What the name of `column` suggests, at most one suggestion per kind.
pub fn for_column(column: &str) -> Vec<Suggestion> {
    let w = words(column);
    let mut out: Vec<Suggestion> = Vec::new();
    for (pattern, sens) in RULES {
        if out.iter().any(|s| s.sensitivity == *sens) {
            continue;
        }
        let hit = w.windows(pattern.len()).any(|win| {
            win.iter()
                .zip(pattern.iter())
                .all(|(a, b)| a.as_str() == *b)
        });
        if hit {
            out.push(Suggestion {
                column: column.to_string(),
                sensitivity: *sens,
                matched: pattern.join(" "),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(name: &str) -> Vec<Sensitivity> {
        for_column(name)
            .into_iter()
            .map(|s| s.sensitivity)
            .collect()
    }

    #[test]
    fn names_are_split_into_words_before_matching() {
        assert_eq!(kinds("customer_email"), vec![Sensitivity::Contact]);
        assert_eq!(kinds("CustomerEmail"), vec![Sensitivity::Contact]);
        assert_eq!(kinds("E-Mail"), vec![Sensitivity::Contact]);
        assert_eq!(kinds("FIRST_NAME"), vec![Sensitivity::Personal]);
        assert_eq!(kinds("date_of_birth"), vec![Sensitivity::Personal]);
        assert_eq!(kinds("iban"), vec![Sensitivity::Financial]);
        assert_eq!(kinds("password_hash"), vec![Sensitivity::Secret]);
        assert_eq!(kinds("apiKey"), vec![Sensitivity::Secret]);
        assert_eq!(
            kinds("patient_phone"),
            vec![Sensitivity::Contact, Sensitivity::Health]
        );
    }

    #[test]
    fn ordinary_names_suggest_nothing() {
        for n in [
            "id",
            "name",
            "product_name",
            "amount",
            "zipper_size",
            "emailed_at_count_x",
            "tokenizer",
        ] {
            let k = kinds(n);
            // `emailed` is not `email`; `tokenizer` is not `token`.
            assert!(k.is_empty(), "{n}: {k:?}");
        }
        assert_eq!(for_column("user_email")[0].matched, "email");
    }
}
