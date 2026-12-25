mod common;

use common::{RefText, Rng};
use notepad::buffer::Buffer;
use notepad::undo::{Command, UndoTree};

fn text(buf: &mut Buffer) -> String {
    let len = buf.scanned_len();
    buf.slice(0, len).unwrap()
}

fn apply(tree: &mut UndoTree, buf: &mut Buffer, cmd: Command) {
    let label = cmd.label();
    let inverse = cmd.apply(buf).unwrap();
    tree.record(cmd, inverse, label);
}

#[test]
fn insert_undo_redo() {
    let mut buf = Buffer::from_text("abc");
    let mut tree = UndoTree::new();
    apply(
        &mut tree,
        &mut buf,
        Command::Insert {
            pos: 3,
            text: "d".into(),
        },
    );
    assert_eq!(text(&mut buf), "abcd");
    assert!(tree.can_undo());
    tree.undo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), "abc");
    assert!(!tree.can_undo());
    assert!(tree.can_redo());
    tree.redo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), "abcd");
}

#[test]
fn delete_undo_restores_exact_text() {
    let mut buf = Buffer::from_text("hello world");
    let mut tree = UndoTree::new();
    apply(
        &mut tree,
        &mut buf,
        Command::Delete {
            pos: 5,
            text: " world".into(),
        },
    );
    assert_eq!(text(&mut buf), "hello");
    tree.undo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), "hello world");
}

#[test]
fn replace_undo_round_trip() {
    let mut buf = Buffer::from_text("foo bar");
    let mut tree = UndoTree::new();
    apply(
        &mut tree,
        &mut buf,
        Command::Replace {
            pos: 4,
            old: "bar".into(),
            new: "baz".into(),
        },
    );
    assert_eq!(text(&mut buf), "foo baz");
    tree.undo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), "foo bar");
    tree.redo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), "foo baz");
}

#[test]
fn edit_after_undo_creates_branch() {
    let mut buf = Buffer::from_text("");
    let mut tree = UndoTree::new();
    apply(
        &mut tree,
        &mut buf,
        Command::Insert {
            pos: 0,
            text: "A".into(),
        },
    );
    apply(
        &mut tree,
        &mut buf,
        Command::Insert {
            pos: 1,
            text: "B".into(),
        },
    );
    assert_eq!(text(&mut buf), "AB");
    tree.undo(&mut buf).unwrap(); // back to "A"
    apply(
        &mut tree,
        &mut buf,
        Command::Insert {
            pos: 1,
            text: "C".into(),
        },
    );
    assert_eq!(text(&mut buf), "AC");
    // The old B branch is preserved: undo to the branch point and list.
    tree.undo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), "A");
    let branches = tree.redo_branches();
    assert_eq!(branches.len(), 2);
    // Default redo follows the most recent branch (C).
    tree.redo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), "AC");
    tree.undo(&mut buf).unwrap();
    // Explicit branch switch to B.
    let b_node = branches
        .iter()
        .find(|(_, label)| label.contains('B'))
        .map(|(id, _)| *id)
        .expect("B branch");
    tree.redo_to(&mut buf, b_node).unwrap();
    assert_eq!(text(&mut buf), "AB");
}

#[test]
fn composite_multi_position_delete_undo_is_exact() {
    // The subtle case: deletes at several positions must undo in reverse
    // application order against the states each inverse was captured in.
    let mut buf = Buffer::from_text("ABCDEFGH");
    let mut tree = UndoTree::new();
    let cmds = vec![
        Command::Delete {
            pos: 5,
            text: "F".into(),
        },
        Command::Delete {
            pos: 3,
            text: "D".into(),
        },
        Command::Delete {
            pos: 1,
            text: "B".into(),
        },
    ];
    apply(
        &mut tree,
        &mut buf,
        Command::Composite {
            label: "multi-delete".into(),
            cmds,
        },
    );
    assert_eq!(text(&mut buf), "ACEGH");
    tree.undo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), "ABCDEFGH");
    tree.redo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), "ACEGH");
}

#[test]
fn composite_multi_position_insert_undo_is_exact() {
    let mut buf = Buffer::from_text("AB");
    let mut tree = UndoTree::new();
    let cmds = vec![
        Command::Insert {
            pos: 2,
            text: "x".into(),
        },
        Command::Insert {
            pos: 0,
            text: "y".into(),
        },
    ];
    apply(
        &mut tree,
        &mut buf,
        Command::Composite {
            label: "multi-insert".into(),
            cmds,
        },
    );
    assert_eq!(text(&mut buf), "yABx");
    tree.undo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), "AB");
    tree.redo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), "yABx");
}

#[test]
fn mixed_composite_undo_is_exact() {
    let mut buf = Buffer::from_text("ABCDEFGH");
    let mut tree = UndoTree::new();
    let cmds = vec![
        Command::Delete {
            pos: 5,
            text: "F".into(),
        },
        Command::Insert {
            pos: 2,
            text: "XY".into(),
        },
        Command::Replace {
            pos: 0,
            old: "A".into(),
            new: "Q".into(),
        },
    ];
    apply(
        &mut tree,
        &mut buf,
        Command::Composite {
            label: "mixed".into(),
            cmds,
        },
    );
    let after = text(&mut buf);
    tree.undo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), "ABCDEFGH");
    tree.redo(&mut buf).unwrap();
    assert_eq!(text(&mut buf), after);
}

#[test]
fn script_replays_from_root() {
    let mut buf = Buffer::from_text("ab");
    let mut tree = UndoTree::new();
    apply(
        &mut tree,
        &mut buf,
        Command::Insert {
            pos: 2,
            text: "c".into(),
        },
    );
    apply(
        &mut tree,
        &mut buf,
        Command::Insert {
            pos: 0,
            text: "z".into(),
        },
    );
    tree.undo(&mut buf).unwrap(); // current is after first insert
    let script = tree.script();
    assert_eq!(script.len(), 1);
    let mut replay = Buffer::from_text("ab");
    let mut replay_tree = UndoTree::new();
    for cmd in script {
        apply(&mut replay_tree, &mut replay, cmd);
    }
    assert_eq!(text(&mut replay), "abc");
}

#[test]
fn property_undo_redo_matches_linear_model() {
    let mut rng = Rng::new(0x0D0);
    for trial in 0..20 {
        let mut buf = Buffer::from_text("");
        let mut tree = UndoTree::new();
        // Linear reference model: history of states + current index.
        let mut history: Vec<String> = vec![String::new()];
        let mut index = 0usize;
        for _ in 0..150 {
            let choice = rng.below(10);
            if choice < 5 {
                // New edit: truncate redo tail in the linear model.
                let pos = rng.below(buf.scanned_len() + 1);
                let text = rng.pick_text(4);
                history.truncate(index + 1);
                let mut reference = RefText::from_str(&history[index]);
                reference.insert(pos, &text);
                history.push(reference.text());
                index += 1;
                apply(&mut tree, &mut buf, Command::Insert { pos, text });
            } else if choice < 8 {
                if index > 0 {
                    index -= 1;
                    tree.undo(&mut buf).unwrap();
                }
            } else if index + 1 < history.len() {
                index += 1;
                tree.redo(&mut buf).unwrap();
            }
            assert_eq!(
                text(&mut buf),
                history[index],
                "trial {trial} diverged at index {index}"
            );
        }
    }
}

#[test]
fn depth_tracks_undo_distance() {
    let mut buf = Buffer::from_text("");
    let mut tree = UndoTree::new();
    assert_eq!(tree.depth(), 0);
    apply(
        &mut tree,
        &mut buf,
        Command::Insert {
            pos: 0,
            text: "a".into(),
        },
    );
    apply(
        &mut tree,
        &mut buf,
        Command::Insert {
            pos: 1,
            text: "b".into(),
        },
    );
    assert_eq!(tree.depth(), 2);
    tree.undo(&mut buf).unwrap();
    assert_eq!(tree.depth(), 1);
}
