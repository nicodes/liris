use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::{
    PHOTO_MAX_ALBUMS, PHOTO_MAX_PHOTOS, Photo, PhotoLibrary, bounded_list, check_id, check_name,
};
use crate::Document;

pub const PHOTO_MAX_TRASH: usize = 24;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TrashEntry {
    pub(super) photo: Photo,
    position: usize,
    #[serde(deserialize_with = "album_slots")]
    albums: Vec<AlbumSlot>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AlbumSlot {
    id: String,
    name: String,
    // None records a removed album, including when the same ID is later reused.
    position: Option<usize>,
}

fn album_slots<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<AlbumSlot>, D::Error> {
    bounded_list::<D, AlbumSlot, PHOTO_MAX_ALBUMS>(de)
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<TrashEntry>, D::Error> {
    bounded_list::<D, TrashEntry, PHOTO_MAX_TRASH>(de)
}

/// Put one catalog photo in Recently deleted, or restore its complete record.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhotoTrashEdit {
    Trash { id: String },
    Restore { id: String },
}

// Retained positions use the combined sequence of live and recently deleted entries.
fn retained_position(live: usize, deleted: impl Iterator<Item = usize>) -> usize {
    let mut positions: Vec<_> = deleted.collect();
    positions.sort_unstable();
    let mut result = live;
    for position in positions {
        if position > result {
            break;
        }
        result += 1;
    }
    result
}

fn live_position(position: usize, deleted: impl Iterator<Item = usize>) -> usize {
    position - deleted.filter(|other| *other < position).count()
}

impl PhotoLibrary {
    pub(super) fn retained_photos(&self) -> impl Iterator<Item = &Photo> {
        self.photos
            .iter()
            .chain(self.trash.iter().map(|entry| &entry.photo))
    }

    pub(super) fn check_trashed_id(&self, id: &str) -> Result<(), String> {
        if self.trash.iter().any(|entry| entry.photo.id == id) {
            return Err(format!(
                "Photo {id:?} is in Recently deleted. Restore it or choose a different ID."
            ));
        }
        Ok(())
    }

    fn trash_index(&self, id: &str) -> Result<usize, String> {
        self.trash
            .iter()
            .position(|entry| entry.photo.id == id)
            .ok_or_else(|| format!("Unknown recently deleted photo {id:?}."))
    }

    fn album_slots(&self, id: &str) -> impl Iterator<Item = usize> {
        self.trash
            .iter()
            .flat_map(|entry| &entry.albums)
            .filter(move |slot| slot.id == id)
            .filter_map(|slot| slot.position)
    }

    pub(super) fn validate_trash(&self, live_ids: &HashSet<&str>) -> Result<(), String> {
        if self.trash.len() > PHOTO_MAX_TRASH {
            return Err(format!(
                "Recently deleted supports at most {PHOTO_MAX_TRASH} entries."
            ));
        }
        let mut ids = HashSet::new();
        let mut positions = HashSet::new();
        for entry in &self.trash {
            let photo = &entry.photo;
            check_id(&photo.id)?;
            check_name(&photo.name, true)?;
            if live_ids.contains(photo.id.as_str()) || !ids.insert(photo.id.as_str()) {
                return Err(format!(
                    "Duplicate recently deleted photo ID {:?}.",
                    photo.id
                ));
            }
            if photo.copy_of.is_some()
                || entry.position >= self.photos.len() + self.trash.len()
                || !positions.insert(entry.position)
            {
                return Err(format!("Invalid recovery record for photo {:?}.", photo.id));
            }
            let mut albums = HashSet::new();
            for album in &entry.albums {
                check_id(&album.id)?;
                check_name(&album.name, false)?;
                if !albums.insert(album.id.as_str()) {
                    return Err(format!(
                        "Duplicate retained membership for photo {:?}.",
                        photo.id
                    ));
                }
                if album.position.is_some() {
                    self.album_index(&album.id)?;
                }
            }
        }
        for album in &self.albums {
            let slots: Vec<_> = self.album_slots(&album.id).collect();
            let mut unique = HashSet::new();
            if slots
                .iter()
                .any(|&slot| slot >= album.photos.len() + slots.len() || !unique.insert(slot))
            {
                return Err(format!("Invalid retained order for album {:?}.", album.id));
            }
        }
        Ok(())
    }

    pub(super) fn forget_photo_slot(&mut self, index: usize) {
        let position = retained_position(index, self.trash.iter().map(|entry| entry.position));
        for entry in &mut self.trash {
            if entry.position > position {
                entry.position -= 1;
            }
        }
    }

    pub(super) fn forget_album_slot(&mut self, id: &str, index: usize) {
        let position = retained_position(index, self.album_slots(id));
        for slot in self.trash.iter_mut().flat_map(|entry| &mut entry.albums) {
            if slot.id == id
                && let Some(value) = &mut slot.position
                && *value > position
            {
                *value -= 1;
            }
        }
    }

    pub(super) fn forget_album(&mut self, id: &str) {
        for slot in self.trash.iter_mut().flat_map(|entry| &mut entry.albums) {
            if slot.id == id {
                slot.position = None;
            }
        }
    }

    fn prepare_trash(&self, id: &str) -> Result<(usize, TrashEntry), String> {
        let index = self.photo_index(id)?;
        let photo = &self.photos[index];
        if self.trash.len() >= PHOTO_MAX_TRASH {
            return Err(format!(
                "Recently deleted is full ({PHOTO_MAX_TRASH} photos). Restore a photo before moving another to Recently deleted."
            ));
        }
        if photo.copy_of.is_some()
            || self
                .photos
                .iter()
                .any(|photo| photo.copy_of.as_deref() == Some(id))
        {
            return Err(
                "Detach linked virtual copies before moving this photo to Recently deleted.".into(),
            );
        }
        if let Some(stack) = self.photo_stack_id(id) {
            return Err(format!(
                "Photo {id:?} belongs to stack {stack:?}. Update or unstack it first."
            ));
        }
        if self.print.has_photo(id) {
            return Err(format!(
                "Photo {id:?} is assigned in the print layout. Unassign it first."
            ));
        }
        let albums = self
            .albums
            .iter()
            .filter_map(|album| {
                let index = album.photos.iter().position(|member| member == id)?;
                Some(AlbumSlot {
                    id: album.id.clone(),
                    name: album.name.clone(),
                    position: Some(retained_position(index, self.album_slots(&album.id))),
                })
            })
            .collect();
        let position = retained_position(index, self.trash.iter().map(|entry| entry.position));
        Ok((
            index,
            TrashEntry {
                photo: photo.clone(),
                position,
                albums,
            },
        ))
    }

    fn prepare_restore(&self, id: &str) -> Result<usize, String> {
        let index = self.trash_index(id)?;
        if self.photos.len() >= PHOTO_MAX_PHOTOS {
            return Err(format!(
                "The active catalog is full ({PHOTO_MAX_PHOTOS} photos). Make room before restoring."
            ));
        }
        if self.photo_index(id).is_ok() {
            return Err(format!(
                "Photo {id:?} already exists in the active catalog."
            ));
        }
        Ok(index)
    }

    fn restore_entry(&mut self, index: usize) -> Result<(), String> {
        let entry = self.trash.remove(index);
        let position = live_position(
            entry.position,
            self.trash.iter().map(|other| other.position),
        );
        for slot in entry.albums {
            if let Some(position) = slot.position {
                let position = live_position(position, self.album_slots(&slot.id));
                let album = self.album_index(&slot.id)?;
                self.albums[album]
                    .photos
                    .insert(position, entry.photo.id.clone());
            }
        }
        self.photos.insert(position, entry.photo);
        Ok(())
    }

    fn preview_trash_entry(&self, entry: &TrashEntry, action: &str) -> Value {
        let albums: Vec<_> = entry
            .albums
            .iter()
            .map(|slot| {
                let name = slot
                    .position
                    .and_then(|_| self.album_index(&slot.id).ok())
                    .map_or(slot.name.as_str(), |index| self.albums[index].name.as_str());
                json!({"id":slot.id,"name":name,"available":slot.position.is_some()})
            })
            .collect();
        json!({"action":action,"photo":entry.photo,"albums":albums})
    }
}

impl Document {
    /// Reads recently deleted Photo catalog records, separately from live queries.
    pub fn read_photo_trash(&self, id: Option<&str>) -> Result<Value, String> {
        let library = &self.photo_library;
        let items = match id {
            Some(id) => &library.trash[library.trash_index(id)?..][..1],
            None => library.trash.as_slice(),
        };
        Ok(
            json!({"trash":items.iter().map(|entry| library.preview_trash_entry(entry,"restore")).collect::<Vec<_>>()}),
        )
    }

    /// Previews whether a catalog photo can move to or from Recently deleted.
    pub fn preview_photo_trash(&self, edit: &PhotoTrashEdit) -> Result<Value, String> {
        let library = &self.photo_library;
        match edit {
            PhotoTrashEdit::Trash { id } => {
                let (_, entry) = library.prepare_trash(id)?;
                Ok(library.preview_trash_entry(&entry, "trash"))
            }
            PhotoTrashEdit::Restore { id } => {
                let entry = &library.trash[library.prepare_restore(id)?];
                Ok(library.preview_trash_entry(entry, "restore"))
            }
        }
    }

    pub(crate) fn edit_photo_trash(&mut self, edit: &PhotoTrashEdit) -> Result<(), String> {
        let library = &mut self.photo_library;
        match edit {
            PhotoTrashEdit::Trash { id } => {
                let (index, entry) = library.prepare_trash(id)?;
                library.photos.remove(index);
                for album in &mut library.albums {
                    album.photos.retain(|member| member != id);
                }
                library.trash.push(entry);
            }
            PhotoTrashEdit::Restore { id } => {
                let index = library.prepare_restore(id)?;
                library.restore_entry(index)?;
            }
        }
        Ok(())
    }
}
