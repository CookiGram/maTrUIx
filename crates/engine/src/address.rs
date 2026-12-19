//! Adresses stables d'un salon ou d'un fil, communes à toutes les vues
//! (onglets, alertes, commande « ouvrir »).
//!
//! Format : `room/<id salon>` ou `room/<id salon>/thread/<id message parent>`.
//! Les caractères `%` et `/` des identifiants sont encodés (`%25`, `%2F`).

use std::fmt;

/// Identifiant d'un salon (`!…` dans Matrix).
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct RoomId(pub String);

/// Identifiant d'un événement (`$…` dans Matrix).
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct EventId(pub String);

/// Ce qu'on ouvre : un salon, ou un fil d'un salon désigné par son message parent.
/// Sérialisée comme son adresse (`room/…[/thread/…]`), utilisable comme clé JSON.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum Target {
    Room(RoomId),
    Thread(RoomId, EventId),
}

impl Target {
    pub fn room(&self) -> &RoomId {
        match self {
            Target::Room(room) | Target::Thread(room, _) => room,
        }
    }

    pub fn to_address(&self) -> String {
        match self {
            Target::Room(room) => format!("room/{}", encode(&room.0)),
            Target::Thread(room, root) => {
                format!("room/{}/thread/{}", encode(&room.0), encode(&root.0))
            }
        }
    }

    pub fn parse(address: &str) -> Result<Target, AddressError> {
        let parts: Vec<&str> = address.split('/').collect();
        match parts.as_slice() {
            ["room", room] if !room.is_empty() => Ok(Target::Room(RoomId(decode(room)?))),
            ["room", room, "thread", root] if !room.is_empty() && !root.is_empty() => Ok(
                Target::Thread(RoomId(decode(room)?), EventId(decode(root)?)),
            ),
            _ => Err(AddressError(address.to_owned())),
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_address())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct AddressError(pub String);

impl fmt::Display for AddressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "adresse invalide : {}", self.0)
    }
}

impl std::error::Error for AddressError {}

fn encode(id: &str) -> String {
    id.replace('%', "%25").replace('/', "%2F")
}

fn decode(part: &str) -> Result<String, AddressError> {
    let mut out = String::with_capacity(part.len());
    let mut rest = part;
    while let Some(pos) = rest.find('%') {
        out.push_str(&rest[..pos]);
        match rest.get(pos + 1..pos + 3) {
            Some("25") => out.push('%'),
            Some(code) if code.eq_ignore_ascii_case("2F") => out.push('/'),
            _ => return Err(AddressError(part.to_owned())),
        }
        rest = &rest[pos + 3..];
    }
    out.push_str(rest);
    Ok(out)
}

impl From<Target> for String {
    fn from(target: Target) -> String {
        target.to_address()
    }
}

impl TryFrom<String> for Target {
    type Error = AddressError;
    fn try_from(address: String) -> Result<Self, AddressError> {
        Target::parse(&address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aller_retour_salon_et_fil() {
        let room = Target::Room(RoomId("!salon-a:exemple".into()));
        assert_eq!(room.to_address(), "room/!salon-a:exemple");
        assert_eq!(Target::parse(&room.to_address()), Ok(room));

        let thread = Target::Thread(RoomId("!a/b%c".into()), EventId("$q1".into()));
        assert_eq!(thread.to_address(), "room/!a%2Fb%25c/thread/$q1");
        assert_eq!(Target::parse(&thread.to_address()), Ok(thread));
    }

    #[test]
    fn adresses_invalides() {
        for bad in [
            "",
            "room",
            "room/",
            "salon/x",
            "room/x/thread",
            "room/x/thread/",
            "room/%zz",
        ] {
            assert!(Target::parse(bad).is_err(), "{bad} devrait être refusée");
        }
    }
}
