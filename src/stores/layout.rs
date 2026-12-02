// SPDX-License-Identifier: GPL-3.0-or-later
//! A store layout is an ordered list of aisles.
//!
//! The two built-in layouts are walking-order guesses for Norwegian shops.
//! They are not published by Coop or Reitan. A user can rename, reorder,
//! add, and delete aisles; the slugs stay put so the dictionary still matches.

/// Index into [`StoreLayout::categories`]. `None` from a categoriser means Annet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CategoryId(pub usize);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aisle {
    pub slug: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreLayout {
    pub name: String,
    pub categories: Vec<Aisle>,
}

impl StoreLayout {
    pub fn position_of_slug(&self, slug: &str) -> Option<CategoryId> {
        self.categories
            .iter()
            .position(|aisle| aisle.slug == slug)
            .map(CategoryId)
    }

    pub fn name_of(&self, id: CategoryId) -> Option<&str> {
        self.categories.get(id.0).map(|aisle| aisle.name.as_str())
    }
}

pub fn builtin_layouts() -> Vec<StoreLayout> {
    vec![coop_mega(), rema_1000()]
}

pub fn coop_mega() -> StoreLayout {
    StoreLayout {
        name: "Coop Mega".into(),
        categories: aisles(&[
            ("produce", "Frukt og grønt"),
            ("bakery", "Brød og bakeri"),
            ("meat", "Kjøtt og fisk"),
            ("deli", "Pålegg"),
            ("dairy", "Meieri og ost"),
            ("eggs", "Egg"),
            ("frozen", "Frysevarer"),
            ("dry", "Tørrvarer"),
            ("canned", "Hermetikk og sauser"),
            ("spices", "Krydder og baking"),
            ("breakfast", "Frokost"),
            ("snacks", "Snacks og godteri"),
            ("drinks", "Drikke"),
            ("household", "Husholdning"),
            ("hygiene", "Hygiene"),
            ("baby", "Baby"),
            ("pets", "Dyremat"),
            ("deposit", "Pant"),
        ]),
    }
}

pub fn rema_1000() -> StoreLayout {
    StoreLayout {
        name: "Rema 1000".into(),
        categories: aisles(&[
            ("produce", "Frukt og grønt"),
            ("bakery", "Brød og bakeri"),
            ("dairy", "Meieri og ost"),
            ("eggs", "Egg"),
            ("deli", "Pålegg"),
            ("meat", "Kjøtt og fisk"),
            ("drinks", "Drikke"),
            ("snacks", "Snacks og godteri"),
            ("breakfast", "Frokost"),
            ("dry", "Tørrvarer"),
            ("canned", "Hermetikk og sauser"),
            ("frozen", "Frysevarer"),
            ("spices", "Krydder og baking"),
            ("household", "Husholdning"),
            ("hygiene", "Hygiene"),
            ("baby", "Baby"),
            ("pets", "Dyremat"),
            ("deposit", "Pant"),
        ]),
    }
}

fn aisles(rows: &[(&str, &str)]) -> Vec<Aisle> {
    rows.iter()
        .map(|(slug, name)| Aisle {
            slug: (*slug).to_string(),
            name: (*name).to_string(),
        })
        .collect()
}
