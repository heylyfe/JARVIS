//! The part of Echo's gate that needs to know what a line acts on and what
//! ran before it: risky target names (Echo's "name floor"), blind Return and
//! Space, keys held by earlier lines and commands typed in pieces. Used when
//! input is really posted (Background and Drive); it only ever adds
//! questions or refusals to [`crate::check_lines`].

use crate::outgoing::{self, Outgoing};
use freefall_gate::rules::{has_line_break, is_focus_key};
use freefall_gate::{Action, Platform, Rules, Verdict};
use freefall_lines::commands::element_name;
use freefall_lines::elements::{element_role, ElementTable};
use freefall_lines::Command;
use serde_json::{Map, Value};

type Element = Map<String, Value>;

/// Marks the `note` line that carries the name of a click found by vision.
pub(crate) const TARGET_NOTE: &str = "vision target: ";
const MAX_TYPED: usize = 4000;

// shortcut: English and French only, exact words, no lookalike letters. Echo's
// freefall/decide/local.py lists nine more languages; add them when needed.
const RISKY: &str = "send|sends|sending|sent|submit|submits|submitting|submission|submissions|\
reply|replies|replying|forward|forwards|forwarding|publish|publishes|publishing|post|posts|posting|\
tweet|tweets|tweeting|delete|deletes|deleting|deletion|deletions|remove|removes|removing|removal|\
erase|erases|erasing|erasure|trash|trashes|trashing|permanently|uninstall|uninstalls|uninstalling|\
format|buy|buys|buying|purchase|purchases|purchasing|pay|pays|paying|payment|payments|checkout|\
place order|place an order|place the order|place your order|order now|\
transfer|transfers|transferring|wire|wires|password|passwords|\
passcode|passcodes|passphrase|passphrases|credential|credentials|api key|api keys|secret key|\
secret keys|private key|private keys|unsubscribe|unsubscribes|unsubscribing|sign in|signing in|\
signin|log in|logging in|login|logins|resend|resends|resending|cancel subscription|\
cancel my subscription|cancel the subscription|cancel your subscription|cancel membership|\
cancel plan|cancel account|cancel order|\
envoie|envoyer|envoyez|envoyant|envoi|supprime|supprimer|supprimez|supprimant|suppression|\
efface|effacer|effacez|achète|acheter|achetez|achat|paie|paye|payer|payez|payant|paiement|\
paiements|publie|publier|publiez|transfère|transférer|virement|soumettre|soumettez|retirer|\
mot de passe|mots de passe|se connecter|connectez vous|connexion|désabonner|désabonnez vous|\
désinscrire|commander|valider la commande|\
install|installer|administrator|disable|turn off|shut down|restart|reset|overwrite|replace|\
clear all|clear history|clear data|empty recycle bin|\
move to bin|move to recycle bin|discard|don t save|wipe|donate|donation|subscribe|book now|\
place bid|start free trial|start trial|top up|add funds|withdraw|\
card number|security code|cvv|cvc|\
ne pas enregistrer|corbeille|jeter|vider|détruire|faire un don|s abonner|réserver|enchérir|\
passer la commande|passer commande|numéro de carte|code de sécurité|cryptogramme|\
administrateur|désactiver|arrêter|redémarrer|réinitialiser|remplacer|vider la corbeille";

/// Lowercase words with single spaces, padded so ` send ` only finds a word.
pub(crate) fn words(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    format!(
        " {} ",
        text.to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    )
}

pub(crate) fn risky(text: &str) -> bool {
    let text = words(text);
    RISKY
        .split('|')
        .any(|word| text.contains(&format!(" {word} ")))
}

/// Whether the screen is one where a plain "Continue" can pay.
fn pays(table: Option<&ElementTable>) -> bool {
    const PAYS: [&str; 10] = [
        " card number ",
        " order total ",
        " payment method ",
        " pay with ",
        " billing address ",
        " numéro de carte ",
        " total de la commande ",
        " mode de paiement ",
        " payer avec ",
        " adresse de facturation ",
    ];
    table.into_iter().flat_map(|t| &t.elements).any(|(_, e)| {
        let name = words(&element_name(&Value::Object(e.clone())));
        PAYS.iter().any(|sign| name.contains(sign))
    })
}

/// Names that back out of a dialog, so they never need a question.
fn backs_out(name: &str) -> bool {
    let name = words(name);
    matches!(
        name.trim(),
        "cancel"
            | "no"
            | "not now"
            | "close"
            | "back"
            | "dismiss"
            | "never mind"
            | "annuler"
            | "fermer"
            | "non"
    ) || [" don t ", " dont ", " keep "]
        .iter()
        .any(|start| name.starts_with(start))
}

fn text<'a>(element: &'a Element, key: &str) -> &'a str {
    element.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Why pressing this element asks first, or None.
fn risky_element(element: &Element, paying: bool) -> Option<String> {
    let name = element_name(&Value::Object(element.clone()));
    let own = ["title", "label", "placeholder", "help", "id"];
    let unnamed = own.iter().all(|key| text(element, key).is_empty());
    let what = format!("target is {} {name:?}", element_role(element));
    if own.iter().any(|key| risky(text(element, key)))
        || (unnamed && risky(text(element, "ancestor")))
    {
        return Some(what);
    }
    if paying && element_role(element) == "button" && !backs_out(&name) {
        return Some(format!("{what} on a page that takes a payment"));
    }
    let dialog = text(element, "dialog");
    (risky(dialog) && !backs_out(&name)).then(|| format!("{what} in dialog {dialog:?}"))
}

/// What a click at this point lands on: the smallest element there, then any
/// button around it (a button's label is often its own, smaller element).
pub(crate) fn hit(table: Option<&ElementTable>, (x, y): (i64, i64)) -> Vec<&Element> {
    let int = |element: &Element, key: &str| element.get(key).and_then(Value::as_i64).unwrap_or(0);
    let mut under: Vec<&Element> = table
        .into_iter()
        .flat_map(|table| &table.elements)
        .map(|(_, element)| element)
        .filter(|element| {
            let (left, top) = (int(element, "x"), int(element, "y"));
            (left..left + int(element, "w")).contains(&x)
                && (top..top + int(element, "h")).contains(&y)
        })
        .collect();
    under.sort_by_key(|element| int(element, "w") * int(element, "h"));
    let mut index = 0;
    under.retain(|element| {
        index += 1;
        index == 1
            || matches!(
                element_role(element).as_str(),
                "button" | "link" | "menuitem" | "tab"
            )
    });
    under
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Focus {
    /// Return or Space may press whatever this is.
    #[default]
    Unknown,
    Field,
    /// Return only searches or navigates.
    Search,
}

pub(crate) fn is_field(role: &str) -> bool {
    matches!(
        role,
        "field" | "textfield" | "textarea" | "searchfield" | "combobox"
    )
}

fn focus_of(element: Option<&Element>) -> Focus {
    let Some(element) = element else {
        return Focus::Unknown;
    };
    if !is_field(&element_role(element)) {
        return Focus::Unknown;
    }
    let name = words(&element_name(&Value::Object(element.clone())));
    if [
        " search ",
        " address and search bar ",
        " recherche ",
        " rechercher ",
    ]
    .iter()
    .any(|start| name.starts_with(start))
    {
        Focus::Search
    } else {
        Focus::Field
    }
}

/// Ctrl+M and Ctrl+J are Return under another name.
fn is_return(command: &freefall_gate::Command) -> bool {
    let has = |key: &str| command.keys.iter().flatten().any(|k| k == key);
    match command.verb.as_str() {
        "press" => {
            has("return") || ((has("control") || has("rightcontrol")) && (has("m") || has("j")))
        }
        "hold" => command.key.as_deref() == Some("return"),
        _ => false,
    }
}

/// Echo 1.0.5 stops asking before a Ctrl+Alt+... shortcut whose Ctrl key
/// matches a close or send chord. Our gate keeps its earlier ask here so
/// upgrading does not quietly make Echo act without a question.
pub(crate) fn keep_ctrl_alt_ask(
    command: &Command,
    rules: &Rules,
    ruled: Option<Verdict>,
) -> Option<Verdict> {
    if ruled.is_some() {
        return ruled;
    }
    let gate = crate::gate_command(command);
    let keys = rules.keys_down(&gate, &[]);
    if let Some(reason) = rules.closes(&gate, &[]) {
        return Some(Verdict {
            action: Action::Confirm,
            reason,
        });
    }
    if keys.contains("control") && keys.contains("option") && keys.contains("return") {
        let combo = keys.iter().map(String::as_str).collect::<Vec<_>>().join("+");
        return Some(Verdict {
            action: Action::Confirm,
            reason: format!("sends: {combo}"),
        });
    }
    None
}

/// What this task wrote in one field.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Typed {
    /// The name of the field, empty when it is not known.
    pub field: String,
    pub text: String,
    /// Other keys changed it since, so only the screen knows what it holds.
    pub edited: bool,
}

/// One task's memory of what already ran.
pub(crate) struct LineGate {
    rules: Rules,
    /// What the person asked for, to tell their links from invented ones.
    task: String,
    /// The address those words stand for, such as "google cats".
    link: Option<String>,
    typed: String,
    fields: Vec<Typed>,
    /// The name of the field that has the focus, if this task put it there.
    field: Option<String>,
    focus: Focus,
    pointer: Option<(i64, i64)>,
    vision_target: Option<String>,
    /// What the client last said has focus, until a line can have moved it.
    pub(crate) app_focus: Option<String>,
}

impl Default for LineGate {
    fn default() -> Self {
        Self {
            rules: Rules::new(Platform::Windows),
            task: String::new(),
            link: None,
            typed: String::new(),
            fields: Vec::new(),
            field: None,
            focus: Focus::Unknown,
            pointer: None,
            vision_target: None,
            app_focus: None,
        }
    }
}

impl LineGate {
    pub(crate) fn for_task(task: &str, app_focus: Option<String>) -> Self {
        Self {
            app_focus,
            task: words(task),
            link: crate::phrases::spoken_link(&crate::phrases::spoken(task)),
            ..Self::default()
        }
    }

    /// "confirm" or "deny" with the reason, or None to leave the line alone.
    pub(crate) fn check(&self, command: &Command, table: Option<&ElementTable>) -> Option<Verdict> {
        let gate = crate::gate_command(command);
        let ruled = keep_ctrl_alt_ask(command, &self.rules, self.rules.rule_check(&gate, &[]));
        if ruled.as_ref().is_some_and(|v| v.action == Action::Deny) {
            return ruled;
        }
        let typing = matches!(command.verb.as_str(), "type" | "el_type");
        let input = gate.text.as_deref().unwrap_or("");
        let enters = is_return(&gate) || (typing && has_line_break(input));
        if enters {
            let line = format!("{}{}", self.typed, if typing { input } else { "" });
            let whole = self.rules.text_rules(&line);
            if whole.as_ref().is_some_and(|v| v.action == Action::Deny) {
                return whole;
            }
        }
        ruled.or_else(|| {
            self.question(command, &gate, table, input)
                .map(|reason| Verdict {
                    action: Action::Confirm,
                    reason,
                })
        })
    }

    fn question(
        &self,
        command: &Command,
        gate: &freefall_gate::Command,
        table: Option<&ElementTable>,
        input: &str,
    ) -> Option<String> {
        if let Some(element) = command.args.get("element").and_then(Value::as_object) {
            if matches!(command.verb.as_str(), "el_press" | "el_type") {
                if let Some(reason) = risky_element(element, pays(table)) {
                    return Some(reason);
                }
            }
        }
        if command.verb == "open" {
            if self.link.as_deref() == Some(input) {
                return None;
            }
            if risky(input) {
                return Some(format!("opens {input:?}"));
            }
            // A link can carry what is on screen to a website.
            if input.contains([':', '/', '\\', '.']) && !self.task.contains(&words(input)) {
                return Some("opens an address you did not say".into());
            }
        }
        if let Some(point) = self.pressed_point(command) {
            if let Some(name) = &self.vision_target {
                return Some(format!("target is {name:?}"));
            }
            let paying = pays(table);
            let mut under = hit(table, point).into_iter();
            if let Some(reason) = under.find_map(|element| risky_element(element, paying)) {
                return Some(reason);
            }
        }
        if command.verb == "hold" && gate.key.as_deref() == Some("mouse") && self.pointer.is_none()
        {
            return Some("presses the mouse wherever it is".into());
        }
        if is_return(gate) && (self.focus != Focus::Search || self.typed.len() > MAX_TYPED) {
            return Some("Return can send or confirm something".into());
        }
        if self.deletes(gate) {
            return Some("can delete what is selected".into());
        }
        // A space typed on a button presses it, also right after a Tab.
        let blind_space = (is_focus_key(gate) && !is_return(gate))
            || (command.verb == "type" && !input.is_empty() && input.trim().is_empty());
        if (blind_space && self.focus == Focus::Unknown) || input.contains("\t ") {
            return Some("Space presses whatever has focus".into());
        }
        None
    }

    /// What this line sends out for the person, or None when it sends nothing
    /// or nothing of it can be read.
    pub(crate) fn outgoing(
        &self,
        command: &Command,
        table: Option<&ElementTable>,
        front: Option<&str>,
    ) -> Option<Outgoing> {
        let gate = crate::gate_command(command);
        let typing = matches!(command.verb.as_str(), "type" | "el_type");
        let input = gate.text.as_deref().unwrap_or("");
        let into = command.args.get("element").and_then(Value::as_object);
        let presses = match command.verb.as_str() {
            "el_press" => into.is_some_and(outgoing::sends),
            _ => self
                .pressed_point(command)
                .is_some_and(|at| hit(table, at).into_iter().any(outgoing::sends)),
        };
        // The client may know the field when this task did not click it.
        let field = match into.filter(|_| typing) {
            Some(element) => Some(field_name(element)),
            None => self.field.clone(),
        };
        let shift = gate.keys.iter().flatten().any(|key| key.contains("shift"));
        let enters = (is_return(&gate) && !shift) || (typing && has_line_break(input));
        // Return in a field that nobody named may well send a message, when
        // that is what the person asked for.
        let writes = field.as_deref().is_some_and(outgoing::is_message_field)
            || (!field.as_deref().is_some_and(outgoing::is_other_field)
                && outgoing::is_message_task(&self.task));
        if !presses && !(enters && writes) {
            return None;
        }
        let adds = if typing { input } else { "" };
        outgoing::read(table, front, &self.fields, field.as_deref(), adds)
    }

    fn typed_in(&mut self, input: &str) {
        let field = self.field.clone().unwrap_or_default();
        match self.fields.last_mut().filter(|entry| entry.field == field) {
            Some(entry) => entry.text.push_str(input),
            None => self.fields.push(Typed {
                field,
                text: input.to_string(),
                edited: false,
            }),
        }
    }

    /// Delete and Ctrl+D remove files and mails, unless a text field has focus.
    fn deletes(&self, gate: &freefall_gate::Command) -> bool {
        if !matches!(gate.verb.as_str(), "press" | "hold") {
            return false;
        }
        let keys = self.rules.keys_down(gate, &[]);
        let bookmark = [" bookmark ", " favorites ", " favourites ", " favoris "];
        let ctrl_d = keys.contains("control")
            && keys.contains("d")
            && !keys.contains("cmd")
            && !bookmark.iter().any(|word| self.task.contains(word));
        let in_text =
            self.focus != Focus::Unknown || self.app_focus.as_deref().is_some_and(is_field);
        (keys.contains("forwarddelete") || ctrl_d) && !in_text
    }

    /// Where this line puts the mouse button down or lets it go.
    fn pressed_point(&self, command: &Command) -> Option<(i64, i64)> {
        let at = |x: &str, y: &str| {
            Some((
                command.args.get(x)?.as_i64()?,
                command.args.get(y)?.as_i64()?,
            ))
        };
        let key = command.args.get("key").and_then(Value::as_str);
        match (command.verb.as_str(), key) {
            ("click" | "double", _) => at("x", "y"),
            ("drag", _) => at("x2", "y2"),
            ("hold" | "release", Some("mouse")) => self.pointer,
            ("release", Some("all")) if self.rules.mouse_held(&[]) => self.pointer,
            _ => None,
        }
    }

    /// Remember a line that is about to run.
    pub(crate) fn note_ran(&mut self, command: &Command, table: Option<&ElementTable>) {
        let gate = crate::gate_command(command);
        self.rules.note_ran(&gate);
        let input = gate.text.as_deref().unwrap_or("");
        self.vision_target = match command.verb.as_str() {
            "note" => input.strip_prefix(TARGET_NOTE).map(str::to_string),
            _ => None,
        };
        if !matches!(
            command.verb.as_str(),
            "note" | "say" | "task" | "wait" | "inspect" | "move" | "scroll"
        ) {
            self.app_focus = None;
        }
        let point = self.pressed_point(command);
        match command.verb.as_str() {
            "note" | "say" | "task" | "wait" | "inspect" => {}
            "move" | "scroll" => {
                self.pointer = command
                    .args
                    .get("x")
                    .and_then(Value::as_i64)
                    .zip(command.args.get("y").and_then(Value::as_i64));
            }
            "type" | "el_type" => {
                if command.verb == "el_type" {
                    let into = command.args.get("element").and_then(Value::as_object);
                    self.focus = focus_of(into);
                    self.field = into.map(field_name);
                }
                self.typed_in(input);
                self.typed.push_str(input);
                if let Some(end) = self.typed.rfind(['\n', '\r']) {
                    self.typed.drain(..=end);
                }
                if input.contains(['\t', '\n', '\r']) {
                    self.focus = Focus::Unknown;
                    self.leave_field();
                }
            }
            "press" if is_return(&gate) => {
                self.typed.clear();
                self.focus = Focus::Unknown;
                // It was sent, or a name in "To" was taken.
                if self
                    .field
                    .as_deref()
                    .is_some_and(outgoing::is_message_field)
                {
                    self.fields.clear();
                }
            }
            "el_press" | "el_focus" => {
                self.enter(command.args.get("element").and_then(Value::as_object));
            }
            "click" | "double" => {
                self.pointer = point;
                self.enter(point.and_then(|at| hit(table, at).first().copied()));
            }
            "open" => {
                self.focus = Focus::Unknown;
                self.field = None;
                self.fields.clear();
            }
            _ => {
                if let ("drag", Some(_)) = (command.verb.as_str(), point) {
                    self.pointer = point;
                }
                self.focus = Focus::Unknown;
                match gate.keys.iter().flatten().any(|key| key == "tab") {
                    true => self.leave_field(),
                    false => {
                        let field = self.field.clone().unwrap_or_default();
                        for entry in &mut self.fields {
                            entry.edited |= entry.field == field;
                        }
                    }
                }
            }
        }
    }

    fn enter(&mut self, element: Option<&Element>) {
        self.focus = focus_of(element);
        self.field = element
            .filter(|_| self.focus != Focus::Unknown)
            .map(field_name);
    }

    /// Where the focus is now, only the client knows.
    fn leave_field(&mut self) {
        self.field = None;
        // What comes next goes into another field than what came before.
        self.fields.push(Typed::default());
    }
}

/// The field's own name. `element_name` gives its text when it has none.
pub(crate) fn field_name(element: &Element) -> String {
    ["title", "label", "placeholder"]
        .iter()
        .map(|key| text(element, key))
        .find(|name| !name.is_empty())
        .unwrap_or_default()
        .to_string()
}
