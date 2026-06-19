use crate::normalize;

/// Representation of a person (author in the book library).
#[derive(Clone, Debug)] // 'Debug' for tests
pub struct Person {
    pub id: String,
    pub first_name: Option<String>,
    pub middle_name: Option<String>,
    pub last_name: Option<String>,
}

/// Concatenates non-empty name parts after [`crate::normalize::normalize_name`].
///
/// Returns `None` if every part is empty or normalizes away.
pub fn normalize(
    last_name: &Option<String>,
    first_name: &Option<String>,
    middle_name: &Option<String>,
) -> Option<String> {
    let names: Vec<String> = [last_name, first_name, middle_name]
        .into_iter()
        .flatten()
        .map(normalize::normalize_name)
        .flatten()
        .collect();

    if names.is_empty() {
        None
    } else {
        Some(names.join(" "))
    }
}

/// Creates a [`Person`] from name parts; sets [`Person::id`] to the normalized full name.
///
/// Panics if normalization yields no name.
pub fn person_create_exn(
    last_name: &Option<String>,
    first_name: &Option<String>,
    middle_name: &Option<String>,
) -> Person {
    let id: String =
        normalize(&last_name, &first_name, &middle_name).expect("name normalized to None");

    Person {
        id,
        first_name: first_name.to_owned(),
        middle_name: middle_name.to_owned(),
        last_name: last_name.to_owned(),
    }
}
