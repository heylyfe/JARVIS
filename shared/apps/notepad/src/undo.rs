//! Undo/redo tree over buffer commands.
//!
//! Every edit is a [`Command`] applied to the buffer; applying returns the
//! exact inverse command valid in the resulting state. The tree keeps both,
//! so undo and redo are single command applications and branching is
//! lossless: editing after an undo grows a new branch instead of discarding
//! history. Multi-cursor edits and replace-all are [`Command::Composite`]
//! values and undo as one step.
//!
//! Correctness argument: member commands of a composite are applied in
//! order and each inverse is captured against the state right after its own
//! command. The composite inverse applies those inverses in reverse order,
//! which walks the buffer back through exactly those states, so position
//! shifts cancel out by construction.

use crate::buffer::{Buffer, BufferError};
use serde::{Deserialize, Serialize};

/// A single editable change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    Insert {
        pos: usize,
        text: String,
    },
    Delete {
        pos: usize,
        text: String,
    },
    Replace {
        pos: usize,
        old: String,
        new: String,
    },
    Composite {
        label: String,
        cmds: Vec<Command>,
    },
}

impl Command {
    pub fn label(&self) -> String {
        match self {
            Self::Insert { text, .. } => format!("insert {:?}", abbrev(text)),
            Self::Delete { text, .. } => format!("delete {:?}", abbrev(text)),
            Self::Replace { .. } => "replace".to_string(),
            Self::Composite { label, .. } => label.clone(),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::Insert { text, .. } | Self::Delete { text, .. } => text.is_empty(),
            Self::Replace { old, new, .. } => old == new,
            Self::Composite { cmds, .. } => cmds.iter().all(Command::is_empty),
        }
    }

    /// Apply to the buffer, returning the inverse command valid in the
    /// resulting state.
    pub fn apply(&self, buf: &mut Buffer) -> Result<Command, BufferError> {
        match self {
            Self::Insert { pos, text } => {
                buf.insert(*pos, text)?;
                Ok(Self::Delete {
                    pos: *pos,
                    text: text.clone(),
                })
            }
            Self::Delete { pos, text } => {
                let len = text.chars().count();
                let actual = buf.delete(*pos, *pos + len)?;
                Ok(Self::Insert {
                    pos: *pos,
                    text: actual,
                })
            }
            Self::Replace { pos, old, new } => {
                let old_len = old.chars().count();
                let actual_old = buf.delete(*pos, *pos + old_len)?;
                buf.insert(*pos, new)?;
                Ok(Self::Replace {
                    pos: *pos,
                    old: new.clone(),
                    new: actual_old,
                })
            }
            Self::Composite { label, cmds } => {
                let mut inverses = Vec::with_capacity(cmds.len());
                for cmd in cmds {
                    inverses.push(cmd.apply(buf)?);
                }
                inverses.reverse();
                Ok(Self::Composite {
                    label: label.clone(),
                    cmds: inverses,
                })
            }
        }
    }
}

fn abbrev(text: &str) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(12).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

#[derive(Debug, Clone)]
struct Node {
    parent: Option<usize>,
    children: Vec<usize>,
    command: Command,
    inverse: Command,
    label: String,
}

/// The undo/redo tree of one tab.
#[derive(Debug, Clone)]
pub struct UndoTree {
    nodes: Vec<Node>,
    root: usize,
    current: usize,
}

impl Default for UndoTree {
    fn default() -> Self {
        Self::new()
    }
}

impl UndoTree {
    pub fn new() -> Self {
        let root = Node {
            parent: None,
            children: Vec::new(),
            command: Command::Composite {
                label: "root".to_string(),
                cmds: Vec::new(),
            },
            inverse: Command::Composite {
                label: "root".to_string(),
                cmds: Vec::new(),
            },
            label: "root".to_string(),
        };
        Self {
            nodes: vec![root],
            root: 0,
            current: 0,
        }
    }

    /// Record an already-applied command and its captured inverse as a new
    /// child of the current node. Returns the new node id.
    pub fn record(&mut self, command: Command, inverse: Command, label: String) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Node {
            parent: Some(self.current),
            children: Vec::new(),
            command,
            inverse,
            label,
        });
        self.nodes[self.current].children.push(id);
        self.current = id;
        id
    }

    pub fn current(&self) -> usize {
        self.current
    }

    pub fn root(&self) -> usize {
        self.root
    }

    pub fn can_undo(&self) -> bool {
        self.current != self.root
    }

    pub fn can_redo(&self) -> bool {
        !self.nodes[self.current].children.is_empty()
    }

    /// Labels of the redo branches available at the current node.
    pub fn redo_branches(&self) -> Vec<(usize, String)> {
        self.nodes[self.current]
            .children
            .iter()
            .map(|&id| (id, self.nodes[id].label.clone()))
            .collect()
    }

    pub fn label_of(&self, node: usize) -> &str {
        &self.nodes[node].label
    }

    /// Distance from the root (number of undo steps available on this
    /// branch).
    pub fn depth(&self) -> usize {
        let mut depth = 0;
        let mut node = self.current;
        while let Some(parent) = self.nodes[node].parent {
            depth += 1;
            node = parent;
        }
        depth
    }

    /// Undo one step. Returns the label of the undone command.
    pub fn undo(&mut self, buf: &mut Buffer) -> Result<Option<String>, BufferError> {
        if !self.can_undo() {
            return Ok(None);
        }
        let node = self.current;
        let inverse = self.nodes[node].inverse.clone();
        inverse.apply(buf)?;
        self.current = self.nodes[node].parent.unwrap_or(self.root);
        Ok(Some(self.nodes[node].label.clone()))
    }

    /// Redo one step along the most recent branch. Returns the label of the
    /// redone command.
    pub fn redo(&mut self, buf: &mut Buffer) -> Result<Option<String>, BufferError> {
        let Some(&child) = self.nodes[self.current].children.last() else {
            return Ok(None);
        };
        self.redo_to(buf, child)
    }

    /// Redo along an explicit branch (see [`UndoTree::redo_branches`]).
    pub fn redo_to(
        &mut self,
        buf: &mut Buffer,
        node: usize,
    ) -> Result<Option<String>, BufferError> {
        if !self.nodes[self.current].children.contains(&node) {
            return Ok(None);
        }
        let command = self.nodes[node].command.clone();
        command.apply(buf)?;
        self.current = node;
        Ok(Some(self.nodes[node].label.clone()))
    }

    /// Forward commands on the path from the root to the current node, for
    /// crash-recovery replay.
    pub fn script(&self) -> Vec<Command> {
        let mut path = Vec::new();
        let mut node = self.current;
        while let Some(parent) = self.nodes[node].parent {
            path.push(self.nodes[node].command.clone());
            node = parent;
        }
        path.reverse();
        path
    }
}
