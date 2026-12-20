use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::{PhotoLibrary, bounded_list, check_id, check_name};
use crate::Document;

pub const PHOTO_MAX_STACKS: usize = 64;
pub const PHOTO_STACK_MAX_MEMBERS: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stack {
    pub(super) id: String,
    name: String,
    #[serde(deserialize_with = "members")]
    members: Vec<String>,
    collapsed: bool,
}

fn members<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<String>, D::Error> {
    bounded_list::<D, String, PHOTO_STACK_MAX_MEMBERS>(de)
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<Stack>, D::Error> {
    bounded_list::<D, Stack, PHOTO_MAX_STACKS>(de)
}

/// A persistent, ordered Photo library stack edit.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhotoStackEdit {
    Create {
        id: String,
        name: String,
        #[serde(deserialize_with = "members")]
        members: Vec<String>,
        #[serde(default)]
        collapsed: bool,
    },
    Update {
        id: String,
        name: String,
        #[serde(deserialize_with = "members")]
        members: Vec<String>,
    },
    SetCover {
        id: String,
        photo: String,
    },
    SetCollapsed {
        id: String,
        collapsed: bool,
    },
    Unstack {
        id: String,
    },
}

impl PhotoStackEdit {
    fn id(&self) -> &str {
        match self {
            Self::Create { id, .. }
            | Self::Update { id, .. }
            | Self::SetCover { id, .. }
            | Self::SetCollapsed { id, .. }
            | Self::Unstack { id } => id,
        }
    }
}

struct Plan {
    index: Option<usize>,
    next: Option<Stack>,
}

impl PhotoLibrary {
    pub(super) fn validate_stacks(&self, photos: &HashSet<&str>) -> Result<(), String> {
        if self.stacks.len() > PHOTO_MAX_STACKS {
            return Err(format!(
                "Photo catalog supports up to {PHOTO_MAX_STACKS} stacks."
            ));
        }
        let mut ids = HashSet::new();
        let mut members = HashSet::new();
        for stack in &self.stacks {
            check_id(&stack.id)?;
            check_name(&stack.name, false)?;
            if !ids.insert(stack.id.as_str()) {
                return Err(format!("Duplicate photo stack ID {:?}.", stack.id));
            }
            if !(2..=PHOTO_STACK_MAX_MEMBERS).contains(&stack.members.len()) {
                return Err(format!(
                    "A photo stack needs 2–{PHOTO_STACK_MAX_MEMBERS} members."
                ));
            }
            for id in &stack.members {
                if !photos.contains(id.as_str()) {
                    return Err(format!(
                        "Stack {:?} references unknown photo {id:?}.",
                        stack.id
                    ));
                }
                if !members.insert(id.as_str()) {
                    return Err(format!("Photo {id:?} is listed more than once in stacks."));
                }
            }
        }
        Ok(())
    }

    pub(super) fn photo_stack_id(&self, photo: &str) -> Option<&str> {
        self.stacks
            .iter()
            .find(|stack| stack.members.iter().any(|id| id == photo))
            .map(|stack| stack.id.as_str())
    }

    fn plan_stack(&self, edit: &PhotoStackEdit) -> Result<Plan, String> {
        let id = edit.id();
        let index = self.stacks.iter().position(|stack| stack.id == id);
        let current = index.map(|i| &self.stacks[i]);
        let next = match edit {
            PhotoStackEdit::Create {
                id,
                name,
                members,
                collapsed,
            } => {
                check_id(id)?;
                if current.is_some() {
                    return Err(format!("Photo stack {id:?} already exists."));
                }
                if self.stacks.len() >= PHOTO_MAX_STACKS {
                    return Err(format!(
                        "Photo catalog supports up to {PHOTO_MAX_STACKS} stacks."
                    ));
                }
                Some(Stack {
                    id: id.clone(),
                    name: name.clone(),
                    members: members.clone(),
                    collapsed: *collapsed,
                })
            }
            _ => {
                let mut stack = current
                    .cloned()
                    .ok_or_else(|| format!("Unknown photo stack {id:?}."))?;
                match edit {
                    PhotoStackEdit::Update { name, members, .. } => {
                        stack.name = name.clone();
                        stack.members = members.clone();
                    }
                    PhotoStackEdit::SetCover { photo, .. } => {
                        let position = stack
                            .members
                            .iter()
                            .position(|member| member == photo)
                            .ok_or_else(|| format!("Photo {photo:?} is not in stack {id:?}."))?;
                        let member = stack.members.remove(position);
                        stack.members.insert(0, member);
                    }
                    PhotoStackEdit::SetCollapsed { collapsed, .. } => stack.collapsed = *collapsed,
                    PhotoStackEdit::Unstack { .. } => return Ok(Plan { index, next: None }),
                    PhotoStackEdit::Create { .. } => unreachable!(),
                }
                Some(stack)
            }
        };
        if let Some(stack) = &next {
            check_name(&stack.name, false)?;
            if !(2..=PHOTO_STACK_MAX_MEMBERS).contains(&stack.members.len()) {
                return Err(format!(
                    "A photo stack needs 2–{PHOTO_STACK_MAX_MEMBERS} members."
                ));
            }
            let mut members = HashSet::new();
            for photo in &stack.members {
                self.photo_index(photo)?;
                if !members.insert(photo) {
                    return Err(format!("Photo {photo:?} appears twice in the stack."));
                }
                if let Some(other) = self.photo_stack_id(photo)
                    && other != id
                {
                    return Err(format!(
                        "Photo {photo:?} already belongs to stack {other:?}."
                    ));
                }
            }
        }
        if next.as_ref() == current {
            return Err(format!("Photo stack {id:?} is unchanged."));
        }
        Ok(Plan { index, next })
    }
}

impl Document {
    /// Reads saved stack definitions, optionally restricted to a stable stack ID.
    pub fn read_photo_stacks(&self, id: Option<&str>) -> Result<Value, String> {
        let stacks = &self.photo_library.stacks;
        let selected = id
            .map(|id| {
                stacks
                    .iter()
                    .find(|stack| stack.id == id)
                    .ok_or_else(|| format!("Unknown photo stack {id:?}."))
            })
            .transpose()?;
        Ok(json!({"stacks":stacks,"stack":selected}))
    }

    /// Previews a complete before and after stack without modifying the catalog.
    pub fn preview_photo_stack(&self, edit: &PhotoStackEdit) -> Result<Value, String> {
        let library = &self.photo_library;
        let plan = library.plan_stack(edit)?;
        Ok(json!({"id":edit.id(),"before":plan.index.map(|i|&library.stacks[i]),"after":plan.next}))
    }

    pub(crate) fn edit_photo_stack(&mut self, edit: &PhotoStackEdit) -> Result<(), String> {
        let library = &mut self.photo_library;
        let plan = library.plan_stack(edit)?;
        match (plan.index, plan.next) {
            (None, Some(stack)) => library.stacks.push(stack),
            (Some(index), Some(stack)) => library.stacks[index] = stack,
            (Some(index), None) => {
                library.stacks.remove(index);
            }
            (None, None) => unreachable!("a valid stack edit has before or after"),
        }
        Ok(())
    }
}
