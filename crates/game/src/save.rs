//! What a save holds (M16), read from its `universe.xml`: the in-game time,
//! the star systems, and each vessel with where it is.

use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Details {
    /// In-game time since the save began.
    pub time: GameTime,
    pub systems: Vec<String>,
    pub vessels: Vec<Vessel>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct GameTime {
    pub years: u32,
    pub months: u32,
    pub weeks: u32,
    pub days: u32,
    pub hours: u32,
    pub minutes: u32,
    pub seconds: f64,
}

impl GameTime {
    /// `1y 2mo 3d 04:05:06`, leaving out the larger units that are zero.
    pub fn short(&self) -> String {
        let mut parts = Vec::new();
        for (n, unit) in [
            (self.years, "y"),
            (self.months, "mo"),
            (self.weeks, "w"),
            (self.days, "d"),
        ] {
            if n > 0 {
                parts.push(format!("{n}{unit}"));
            }
        }
        parts.push(format!(
            "{:02}:{:02}:{:02}",
            self.hours,
            self.minutes,
            self.seconds.floor() as u32
        ));
        parts.join(" ")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Vessel {
    pub name: String,
    /// A kitten out on its own (EVA), not a craft.
    pub kitten: bool,
    /// The body it moves around, e.g. `Earth`.
    pub body: Option<String>,
    /// e.g. `LowOrbit`.
    pub region: Option<String>,
    /// e.g. `Freefall`.
    pub situation: Option<String>,
    /// Dry mass plus propellant, in kg.
    pub mass_kg: Option<f64>,
}

/// The details of the save in `universe_xml`.
pub fn read(universe_xml: &str) -> Result<Details, String> {
    let doc = roxmltree::Document::parse(universe_xml).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    let mut details = Details::default();
    if let Some(t) = child(root, "GameTime") {
        let int = |a| t.attribute(a).and_then(|v| v.parse().ok()).unwrap_or(0);
        details.time = GameTime {
            years: int("Years"),
            months: int("Months"),
            weeks: int("Weeks"),
            days: int("Days"),
            hours: int("Hours"),
            minutes: int("Minutes"),
            seconds: t
                .attribute("Seconds")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0.),
        };
    }
    for system in root.children().filter(|c| c.has_tag_name("System")) {
        if let Some(id) = child(system, "Id").and_then(|i| i.attribute("Id")) {
            details.systems.push(id.to_string());
        }
        for v in system
            .children()
            .filter(|c| c.has_tag_name("Vehicle") || c.has_tag_name("Kitten"))
        {
            let text = |n: Option<roxmltree::Node>| {
                n.and_then(|n| n.text())
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(str::to_string)
            };
            let kg = |n: Option<roxmltree::Node>| {
                n.and_then(|n| n.attribute("Kg"))
                    .and_then(|k| k.parse::<f64>().ok())
            };
            let dry = kg(child(v, "InertMass"));
            let propellant = child(v, "ResourceManager")
                .map(|r| {
                    r.descendants()
                        .filter(|d| d.has_tag_name("PropellantMass"))
                        .filter_map(|d| kg(Some(d)))
                        .sum::<f64>()
                })
                .unwrap_or(0.);
            details.vessels.push(Vessel {
                name: v.attribute("Id").unwrap_or_default().to_string(),
                kitten: v.has_tag_name("Kitten"),
                body: child(v, "ParentBody")
                    .and_then(|b| b.attribute("Id"))
                    .map(str::to_string),
                region: text(child(v, "Region")),
                situation: text(child(v, "KinematicState").and_then(|k| child(k, "Situation"))),
                mass_kg: dry.map(|d| d + propellant),
            });
        }
    }
    Ok(details)
}

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(tag))
}

/// `LowOrbit` as `Low orbit`, for the game's names of regions and
/// situations.
pub fn words(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if i > 0 && c.is_uppercase() {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_time_systems_and_vessels() {
        let xml = r#"<UniverseData>
          <GameTime Years="0" Months="1" Weeks="0" Days="2" Hours="3" Minutes="4" Seconds="5.9" />
          <System><Id Id="Sol" />
            <Vehicle Id="Gemini7">
              <InertMass Kg="3000" />
              <ParentBody Id="Earth" />
              <KinematicState><Situation>Freefall</Situation></KinematicState>
              <ResourceManager><PropellantMass Kg="396" /></ResourceManager>
              <Region>LowOrbit</Region>
            </Vehicle>
            <Kitten Id="Hunter"><InertMass Kg="50" /><Region>Surface</Region></Kitten>
          </System></UniverseData>"#;
        let d = read(xml).unwrap();
        assert_eq!(d.time.short(), "1mo 2d 03:04:05");
        assert_eq!(d.systems, ["Sol"]);
        assert_eq!(d.vessels.len(), 2);
        let g = &d.vessels[0];
        assert_eq!(g.body.as_deref(), Some("Earth"));
        assert_eq!(g.situation.as_deref(), Some("Freefall"));
        assert_eq!(g.mass_kg, Some(3396.));
        assert!(d.vessels[1].kitten && d.vessels[1].body.is_none());
        assert_eq!(words("LowOrbit"), "Low orbit");
        assert!(read("not xml").is_err());
    }
}
