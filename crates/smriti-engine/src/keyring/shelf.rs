//! The key shelf of a place: a copy of every wrapped data key at each online place, so the
//! loss of the home is not the loss of the data keys. A shelf item is the key as the home keeps
//! it, wrapped by AES-KW under its tenant's KEK, with its description (tenant, owner, moment)
//! sealed under the data key itself: a place learns nothing from its shelf until a KEK unwraps
//! it. Items are written create-only by the place's own safe write (temporary file, flush,
//! rename without replacing, read back), one file per data key and KEK, never on a removable
//! volume:
//!
//! ```text
//! keys/<data key id hex>/<kek id hex>:
//!   smriti-key-shelf 1
//!   id <32 hex>
//!   kek <16 hex>
//!   wrapped <80 hex>
//!   description <hex of AES-256-GCM(tenant, owner, created) under HKDF(data key, kek)>
//! ```

use std::io::Read;
use std::ops::ControlFlow;
use std::time::Duration;

use smriti_store::{
    DataKey, DataKeyId, Key, Listed, Owner, Place, PlaceError, Prefix, WRAPPED_KEY_BYTES,
    open_description, seal_description, to_hex,
};

use super::data_keys::{Entry, hex};
use super::refusal::KeyError;
use super::tenant::TenantName;
use crate::key_ledger::KeyId;

/// The folder of the shelf at a place.
pub const SHELF_FOLDER: &str = "keys";
/// The first line of a shelf item.
const SHELF_HEADER: &str = "smriti-key-shelf 1";
/// The longest shelf item read.
const ITEM_BYTES_MAX: u64 = 2_048;
/// How long a removal from a shelf may take, on the place's clock.
const REMOVAL_MS: u64 = 60_000;

/// One item of a shelf as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelfItem {
    /// The data key's id.
    pub id: DataKeyId,
    /// The KEK it is wrapped under.
    pub kek: KeyId,
    /// The wrapped key.
    pub wrapped: [u8; WRAPPED_KEY_BYTES],
    /// The sealed description.
    pub description: Vec<u8>,
}

fn item_key(id: &DataKeyId, kek: &KeyId) -> Result<Key, PlaceError> {
    let text = format!("{SHELF_FOLDER}/{}/{}", id.as_hex(), to_hex(kek));
    Key::new(&text).map_err(PlaceError::InvalidKey)
}

fn folder_of(id: &DataKeyId) -> Result<Prefix, PlaceError> {
    Prefix::new(&format!("{SHELF_FOLDER}/{}", id.as_hex())).map_err(PlaceError::InvalidKey)
}

/// The description sealed in an item: the entry's tenant, owner and moment.
fn description_text(entry: &Entry) -> String {
    let owner = match entry.owner {
        Owner::Object(object) => format!("object {}", to_hex(&object)),
        Owner::Archive => "archive".to_owned(),
    };
    format!(
        "tenant {}\nowner {owner}\ncreated {}\n",
        entry.tenant, entry.created_ms
    )
}

/// The bytes of the shelf item of `entry`, whose data key is `key`.
fn item_bytes(entry: &Entry, key: &DataKey) -> Result<Vec<u8>, PlaceError> {
    let sealed = seal_description(key, &entry.kek, description_text(entry).as_bytes())?;
    let text = format!(
        "{SHELF_HEADER}\nid {}\nkek {}\nwrapped {}\ndescription {}\n",
        entry.id.as_hex(),
        to_hex(&entry.kek),
        to_hex(&entry.wrapped),
        to_hex(&sealed)
    );
    Ok(text.into_bytes())
}

/// Puts the item of `entry` on the shelf of `place`; an item already there is kept.
pub fn put(place: &dyn Place, entry: &Entry, key: &DataKey) -> Result<(), PlaceError> {
    let bytes = item_bytes(entry, key)?;
    match place.put_new(&item_key(&entry.id, &entry.kek)?, &mut bytes.as_slice()) {
        Ok(_) | Err(PlaceError::Exists { .. }) => Ok(()),
        Err(error) => Err(error),
    }
}

/// The keys of the items of data key `id` on the shelf of `place`.
fn items_of(place: &dyn Place, id: &DataKeyId) -> Result<Vec<Key>, PlaceError> {
    let mut keys = Vec::new();
    let _end = place.list(&folder_of(id)?, &mut |listed: Listed| {
        keys.push(listed.key);
        ControlFlow::Continue(())
    })?;
    Ok(keys)
}

/// Removes every item of data key `id` from the shelf of `place` but the one under `keep`;
/// how many were removed.
pub fn remove(place: &dyn Place, id: &DataKeyId, keep: Option<&KeyId>) -> Result<u64, PlaceError> {
    let kept = keep.map(|kek| item_key(id, kek)).transpose()?;
    let mut removed = 0_u64;
    for key in items_of(place, id)? {
        if Some(&key) == kept.as_ref() {
            continue;
        }
        let before = place.now().plus(Duration::from_millis(REMOVAL_MS));
        match place.remove(&key, before) {
            Ok(_) | Err(PlaceError::NotFound(_)) => removed = removed.saturating_add(1),
            Err(error) => return Err(error),
        }
    }
    Ok(removed)
}

/// Every item on the shelf of `place`; items that do not read are left out.
pub fn read_all(place: &dyn Place) -> Result<Vec<ShelfItem>, PlaceError> {
    let prefix = Prefix::new(SHELF_FOLDER).map_err(PlaceError::InvalidKey)?;
    let mut keys = Vec::new();
    let _end = place.list(&prefix, &mut |listed: Listed| {
        keys.push(listed.key);
        ControlFlow::Continue(())
    })?;
    let mut items = Vec::new();
    for key in keys {
        let mut text = String::new();
        let reader = place.get(&key)?;
        let read = reader.take(ITEM_BYTES_MAX).read_to_string(&mut text);
        if read.is_ok() {
            items.extend(parse(&text));
        }
    }
    Ok(items)
}

/// The item in `text`, read strictly.
fn parse(text: &str) -> Option<ShelfItem> {
    let lines: Vec<&str> = text.lines().collect();
    let [header, id, kek, wrapped, description] = lines.as_slice() else {
        return None;
    };
    if *header != SHELF_HEADER {
        return None;
    }
    let description = description.strip_prefix("description ")?;
    let bytes: Option<Vec<u8>> = description
        .as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect();
    Some(ShelfItem {
        id: DataKeyId(hex(id.strip_prefix("id ")?)?),
        kek: hex(kek.strip_prefix("kek ")?)?,
        wrapped: hex(wrapped.strip_prefix("wrapped ")?)?,
        description: bytes?,
    })
}

/// The home's entry for `item`, whose data key `key` its KEK unwrapped: its description opened
/// and read strictly.
pub fn entry_of(item: &ShelfItem, key: &DataKey) -> Result<Entry, KeyError> {
    let unreadable = || KeyError::Place(PlaceError::Internal("a shelf item's description"));
    let text = open_description(key, &item.kek, &item.description).map_err(KeyError::Place)?;
    let text = String::from_utf8(text).map_err(|_bad| unreadable())?;
    let lines: Vec<&str> = text.lines().collect();
    let [tenant, owner, created] = lines.as_slice() else {
        return Err(unreadable());
    };
    let owner = match owner.strip_prefix("owner ").ok_or_else(unreadable)? {
        "archive" => Owner::Archive,
        other => {
            let object = other.strip_prefix("object ").and_then(hex::<32>);
            Owner::Object(object.ok_or_else(unreadable)?)
        }
    };
    let tenant = tenant.strip_prefix("tenant ").and_then(TenantName::new);
    let created = created
        .strip_prefix("created ")
        .and_then(|ms| ms.parse().ok());
    Ok(Entry {
        id: item.id,
        tenant: tenant.ok_or_else(unreadable)?,
        owner,
        kek: item.kek,
        wrapped: item.wrapped,
        created_ms: created.ok_or_else(unreadable)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-ENGINE-025
    #[test]
    fn an_item_reads_back_and_its_description_opens_only_with_its_key() {
        let key = DataKey::random().unwrap();
        let entry = Entry {
            id: DataKeyId([1; 16]),
            tenant: TenantName::new("office").unwrap(),
            owner: Owner::Object([2; 32]),
            kek: [3; 8],
            wrapped: [4; WRAPPED_KEY_BYTES],
            created_ms: 9,
        };
        let text = String::from_utf8(item_bytes(&entry, &key).unwrap()).unwrap();
        assert!(!text.contains("office"), "the description is sealed");
        let item = parse(&text).unwrap();
        assert_eq!(entry_of(&item, &key).unwrap(), entry);
        let other = DataKey::random().unwrap();
        assert!(entry_of(&item, &other).is_err());
        assert!(parse(&text.replace(SHELF_HEADER, "smriti-key-shelf 2")).is_none());
    }
}
