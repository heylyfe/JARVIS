//! What people say for the commands that need no language model.

use crate::apps;
use crate::uia::normalize;
use crate::PlanContext;
use freefall_client_core::open::{bare_web_address, link_url};
use freefall_lines::keys::parse_combo;

/// Phrases that are one known command, so they skip the model. Every line still
/// passes the safety gate, which asks before the ones that close something.
/// The idea follows Echo's `src/freefall/instant.py` (MIT).
#[rustfmt::skip]
const PHRASES: &[(&str, &[&str])] = &[
    ("press ctrl+t", &[
        "new tab", "open a new tab", "open new tab", "nouvel onglet", "ouvre un nouvel onglet",
    ]),
    ("press ctrl+w", &[
        "close tab", "close the tab", "close this tab", "ferme l'onglet", "ferme cet onglet",
    ]),
    ("press ctrl+shift+t", &[
        "reopen tab", "reopen the tab", "reopen closed tab", "rouvre l'onglet",
        "open the last closed tab", "bring back the tab", "undo close tab",
        "rouvre le dernier onglet",
    ]),
    ("press ctrl+tab", &["next tab", "go to the next tab", "onglet suivant"]),
    ("press ctrl+shift+tab", &[
        "previous tab", "go to the previous tab", "last tab", "onglet précédent",
    ]),
    ("press ctrl+n", &[
        "new window", "open a new window", "nouvelle fenêtre", "open new window",
        "ouvre une nouvelle fenêtre",
    ]),
    ("press alt+left", &[
        "go back", "back", "previous page", "retour", "reviens en arrière", "page précédente",
    ]),
    ("press alt+right", &["go forward", "forward", "next page", "page suivante"]),
    ("press f5", &[
        "refresh", "reload", "refresh the page", "reload the page", "actualise",
        "actualise la page", "recharge la page",
    ]),
    ("press ctrl+l", &[
        "address bar", "go to the address bar", "barre d'adresse", "select the address bar",
        "va à la barre d'adresse",
    ]),
    ("press ctrl+f", &[
        "find", "find on this page", "search this page", "cherche dans la page",
        "find in this page", "search in this page", "recherche dans la page",
    ]),
    ("press ctrl+c", &[
        "copy", "copy that", "copy this", "copy it", "copie", "copie ça", "copier",
    ]),
    ("press ctrl+x", &["cut", "cut that", "cut this", "coupe", "coupe ça", "couper"]),
    ("press ctrl+v", &[
        "paste", "paste that", "paste it", "paste here", "colle", "colle ça", "coller",
    ]),
    ("press ctrl+z", &[
        "undo", "undo that", "annule ça", "annuler", "undo this", "undo it", "take that back",
        "défais ça",
    ]),
    ("press ctrl+y", &[
        "redo", "redo that", "rétablis", "rétablir", "redo this", "redo it", "refais ça",
    ]),
    ("press ctrl+a", &[
        "select all", "select everything", "sélectionne tout", "tout sélectionner",
        "highlight everything", "select the whole thing",
    ]),
    ("press ctrl+s", &[
        "save", "save this", "save it", "save the file", "enregistre", "sauvegarde", "save that",
        "save my work", "save the document", "enregistre ça", "sauvegarde ça",
        "enregistre le fichier",
    ]),
    ("press ctrl+=", &[
        "zoom in", "bigger", "zoome", "agrandis", "make it bigger", "make the text bigger",
        "zoom avant",
    ]),
    ("press ctrl+-", &[
        "zoom out", "smaller", "dézoome", "réduis le zoom", "make it smaller",
        "make the text smaller", "zoom arrière",
    ]),
    ("press ctrl+0", &[
        "reset zoom", "actual size", "normal size", "zoom normal", "zoom 100", "reset the zoom",
        "réinitialise le zoom",
    ]),
    ("press f11", &[
        "full screen", "fullscreen", "exit full screen", "plein écran", "go full screen",
        "make it full screen", "leave full screen", "quitte le plein écran",
        "mets en plein écran",
    ]),
    ("press ctrl+home", &[
        "go to the top", "scroll to the top", "top of the page", "tout en haut",
        "haut de la page",
    ]),
    ("press ctrl+end", &[
        "go to the bottom", "scroll to the bottom", "bottom of the page", "tout en bas",
        "bas de la page",
    ]),
    ("press volumeup", &[
        "volume up", "turn it up", "turn up the volume", "louder", "monte le son", "plus fort",
        "increase the volume", "raise the volume", "make it louder", "augmente le son",
        "augmente le volume", "monte le volume",
    ]),
    ("press volumedown", &[
        "volume down", "turn it down", "turn down the volume", "quieter", "baisse le son",
        "moins fort", "decrease the volume", "lower the volume", "make it quieter",
        "diminue le son", "baisse le volume", "diminue le volume",
    ]),
    ("press mute", &[
        "mute", "unmute", "mute the sound", "coupe le son", "remets le son", "turn the sound off",
        "turn the sound on", "turn off the sound", "turn on the sound", "unmute the sound",
        "muet",
    ]),
    ("press win+d", &[
        "show desktop", "show my desktop", "show the desktop", "affiche le bureau",
        "montre le bureau", "go to the desktop", "go to my desktop", "hide everything",
        "va sur le bureau",
    ]),
    ("press win+down", &[
        "minimize", "minimize this", "minimize the window", "minimise la fenêtre",
        "réduis la fenêtre", "minimise", "minimise this", "minimise the window",
        "make the window smaller",
    ]),
    ("press win+up", &[
        "maximize", "maximize this", "maximize the window", "agrandis la fenêtre", "maximise",
        "maximise this", "maximise the window", "make the window bigger",
    ]),
    ("press win+left", &[
        "snap left", "move the window left", "fenêtre à gauche", "put this on the left",
        "put the window on the left", "mets la fenêtre à gauche",
    ]),
    ("press win+right", &[
        "snap right", "move the window right", "fenêtre à droite", "put this on the right",
        "put the window on the right", "mets la fenêtre à droite",
    ]),
    ("press alt+tab", &[
        "switch window", "switch windows", "previous window", "last window", "change de fenêtre",
        "go to the last window", "go to the previous window", "fenêtre précédente",
    ]),
    ("press win+tab", &[
        "show all windows", "show my windows", "task view", "montre toutes les fenêtres",
        "show me all windows", "show all my windows", "all windows", "toutes les fenêtres",
    ]),
    ("press alt+f4", &[
        "close window", "close the window", "close this window", "close the app",
        "close this app", "ferme la fenêtre", "ferme l'application",
    ]),
    ("press win", &[
        "start menu", "open the start menu", "open start", "menu démarrer",
        "ouvre le menu démarrer",
    ]),
    ("press win+i", &[
        "windows settings", "open windows settings", "paramètres windows",
        "ouvre les paramètres windows",
    ]),
    ("press win+n", &[
        "notifications", "show notifications", "open notifications", "montre les notifications",
        "calendar flyout", "ouvre les notifications", "affiche les notifications",
    ]),
    ("press win+shift+s", &[
        "screenshot", "take a screenshot", "capture d'écran", "fais une capture d'écran",
        "take screenshot", "screenshot this", "capture the screen", "capture l'écran",
        "prends une capture d'écran",
    ]),
    ("press win+v", &[
        "clipboard history", "open clipboard history", "historique du presse-papiers",
        "show clipboard history", "show my clipboard", "show the clipboard",
        "ouvre le presse-papiers",
    ]),
    ("press win+.", &[
        "emoji", "emojis", "open the emoji panel", "ouvre les emojis", "emoji panel",
        "open emojis", "show emojis", "insert an emoji", "montre les emojis",
    ]),
    ("press escape", &[
        "escape", "press escape", "close the menu", "échap", "ferme le menu", "close this menu",
        "close the popup", "get out of this", "ferme ça", "close that",
    ]),
    ("press tab", &["next field", "champ suivant"]),
    ("press shift+tab", &["previous field", "champ précédent"]),
    ("press ctrl+shift+n", &[
        "incognito", "incognito window", "new incognito window", "open an incognito window",
        "private window", "new private window", "open a private window", "new folder",
        "make a new folder", "fenêtre privée", "navigation privée", "nouveau dossier",
        "crée un nouveau dossier",
    ]),
    ("press ctrl+h", &[
        "browser history", "show my history", "show history", "open history", "historique",
        "montre l'historique", "ouvre l'historique",
    ]),
    ("press ctrl+d", &[
        "bookmark this", "bookmark this page", "add a bookmark", "add to favorites",
        "add to favourites", "ajoute aux favoris",
    ]),
    ("press ctrl+shift+b", &[
        "bookmarks bar", "show the bookmarks bar", "hide the bookmarks bar", "barre de favoris",
    ]),
    ("press ctrl+shift+o", &[
        "bookmark manager", "show my bookmarks", "show bookmarks", "open bookmarks",
        "montre les favoris", "ouvre les favoris",
    ]),
    ("press ctrl+shift+r", &[
        "hard refresh", "force refresh", "force reload", "recharge complètement",
    ]),
    ("press f12", &[
        "developer tools", "open developer tools", "dev tools", "open dev tools",
        "outils de développement",
    ]),
    ("press f3", &["find next", "next match", "next result", "résultat suivant"]),
    ("press shift+f3", &[
        "find previous", "previous match", "previous result", "résultat précédent",
    ]),
    ("press alt+home", &["home page", "go to the home page", "page d'accueil"]),
    ("press ctrl+p", &[
        "print", "print this", "print this page", "print the page", "imprime", "imprime ça",
        "imprime la page",
    ]),
    ("press ctrl+o", &["open a file", "open file", "ouvre un fichier"]),
    ("press ctrl+shift+s", &["save as", "save this as", "enregistre sous", "enregistrer sous"]),
    ("press ctrl+b", &[
        "bold", "make it bold", "make this bold", "make that bold", "en gras", "mets en gras",
    ]),
    ("press ctrl+i", &[
        "italic", "italics", "make it italic", "make this italic", "en italique",
        "mets en italique",
    ]),
    ("press ctrl+u", &[
        "underline", "underline this", "underline that", "souligne", "souligne ça",
    ]),
    ("press ctrl+k", &["insert a link", "add a link", "insère un lien", "ajoute un lien"]),
    ("press ctrl+shift+v", &[
        "paste as plain text", "paste without formatting", "paste plain text",
        "colle sans mise en forme", "colle en texte brut",
    ]),
    ("press home", &[
        "start of the line", "go to the start of the line", "beginning of the line",
        "début de la ligne", "va au début de la ligne",
    ]),
    ("press end", &[
        "end of the line", "go to the end of the line", "fin de la ligne",
        "va à la fin de la ligne",
    ]),
    ("press ctrl+left", &["previous word", "back a word", "mot précédent"]),
    ("press ctrl+right", &["next word", "forward a word", "mot suivant"]),
    ("press ctrl+shift+left", &[
        "select the last word", "select the previous word", "select last word",
        "sélectionne le dernier mot", "sélectionne le mot précédent",
    ]),
    ("press ctrl+shift+right", &["select the next word", "sélectionne le mot suivant"]),
    ("press shift+home", &[
        "select to the start of the line", "sélectionne jusqu'au début de la ligne",
    ]),
    ("press shift+end", &[
        "select to the end of the line", "sélectionne jusqu'à la fin de la ligne",
    ]),
    ("press ctrl+backspace", &[
        "delete the last word", "delete last word", "delete that word", "remove the last word",
        "scratch that word", "efface le dernier mot", "supprime le dernier mot",
    ]),
    ("press backspace", &[
        "backspace", "delete the last letter", "erase the last letter",
        "efface la dernière lettre",
    ]),
    ("press f2", &[
        "rename", "rename this", "rename it", "rename the file", "renomme", "renomme ça",
        "renomme le fichier",
    ]),
    ("press alt+up", &[
        "parent folder", "go up a folder", "up one folder", "go to the parent folder",
        "dossier parent",
    ]),
    ("press win+e", &[
        "file explorer", "open file explorer", "open the file explorer", "open explorer",
        "show my files", "open my files", "explorateur de fichiers",
        "ouvre l'explorateur de fichiers", "ouvre mes fichiers",
    ]),
    ("press win+x", &["power menu", "power user menu"]),
    ("press win+a", &[
        "quick settings", "open quick settings", "show quick settings", "paramètres rapides",
        "ouvre les paramètres rapides",
    ]),
    ("press win+s", &[
        "search windows", "search my pc", "open windows search", "recherche windows",
        "ouvre la recherche windows",
    ]),
    ("press win+h", &["voice typing", "start voice typing", "saisie vocale"]),
    ("press win+p", &["second screen", "second screen options", "projection", "deuxième écran"]),
    ("press win+k", &[
        "cast", "cast my screen", "cast the screen", "connect a wireless display",
        "diffuse mon écran",
    ]),
    ("press win+m", &[
        "minimize everything", "minimise everything", "minimize all windows",
        "minimise all windows", "minimize all", "réduis tout", "réduis toutes les fenêtres",
    ]),
    ("press win+shift+m", &[
        "restore all windows", "restore the windows", "bring the windows back",
        "bring my windows back", "restaure les fenêtres",
    ]),
    ("press win+home", &[
        "minimize the other windows", "minimise the other windows", "minimize the others",
        "hide the other windows", "réduis les autres fenêtres",
    ]),
    ("press win+z", &[
        "snap layouts", "show snap layouts", "window layouts", "disposition des fenêtres",
    ]),
    ("press win+shift+left", &[
        "move to the left screen", "move this to the left screen",
        "move the window to the left screen", "écran de gauche",
    ]),
    ("press win+shift+right", &[
        "move to the other screen", "move this to the other screen",
        "move the window to the other screen", "move this to my other screen",
        "move to the right screen", "move this to the right screen", "autre écran",
        "mets la fenêtre sur l'autre écran",
    ]),
    ("press win+ctrl+d", &[
        "new desktop", "new virtual desktop", "open a new desktop", "make a new desktop",
        "nouveau bureau",
    ]),
    ("press win+ctrl+right", &[
        "next desktop", "go to the next desktop", "switch desktop", "switch desktops",
        "bureau suivant",
    ]),
    ("press win+ctrl+left", &[
        "previous desktop", "go to the previous desktop", "last desktop", "bureau précédent",
    ]),
    ("press win+t", &["go to the taskbar", "focus the taskbar", "barre des tâches"]),
    ("press win+b", &["system tray", "go to the system tray", "show hidden icons"]),
    ("press win+g", &["game bar", "open the game bar", "open game bar", "ouvre la barre de jeu"]),
    ("press win+=", &[
        "magnifier", "turn on the magnifier", "open the magnifier", "magnify", "loupe",
        "ouvre la loupe",
    ]),
    ("press win+escape", &["turn off the magnifier", "close the magnifier", "ferme la loupe"]),
    ("press ctrl+shift+escape", &[
        "task manager", "open task manager", "open the task manager", "show me the task manager",
        "gestionnaire des tâches", "ouvre le gestionnaire des tâches",
    ]),
    ("press ctrl+pagedown", &["next sheet", "next page tab", "feuille suivante"]),
    ("press ctrl+pageup", &["previous sheet", "feuille précédente"]),
    ("press shift+f10", &[
        "right click menu", "open the right click menu", "context menu", "menu contextuel",
    ]),
    ("press win+alt+k", &[
        "mute my mic", "mute my microphone", "unmute my mic", "unmute my microphone",
        "coupe mon micro", "remets mon micro",
    ]),
    ("press ctrl+alt+t", &[
        "copy the text on my screen", "copy text from the screen",
        "copie le texte à l'écran",
    ]),
    ("press ctrl+shift+a", &["search tabs", "search my tabs", "find a tab", "cherche un onglet"]),
    ("press ctrl+down", &["next paragraph", "paragraphe suivant"]),
    ("press ctrl+up", &["previous paragraph", "paragraphe précédent"]),
    ("press ctrl+shift+down", &["select the next paragraph", "sélectionne le paragraphe suivant"]),
    ("press shift+down", &["select the next line", "sélectionne la ligne suivante"]),
    ("press win+ctrl+f4", &[
        "close this desktop", "close the desktop", "close this virtual desktop", "ferme ce bureau",
    ]),
    ("press up", &["arrow up", "up arrow", "move up", "go up", "flèche du haut", "monte"]),
    ("press down", &["arrow down", "down arrow", "move down", "go down", "flèche du bas"]),
    ("press left", &["arrow left", "left arrow", "move left", "go left", "flèche de gauche"]),
    ("press right", &["arrow right", "right arrow", "move right", "go right", "flèche de droite"]),
];
/// Pages of Windows Settings, by what people call them. `open` takes such an
/// address by name only and changes nothing.
#[rustfmt::skip]
const SETTINGS: &[(&str, &[&str])] = &[
    ("display", &[
        "display", "screen", "screen resolution", "resolution", "monitor", "brightness",
        "affichage", "écran", "luminosité",
    ]),
    ("nightlight", &["night light", "blue light", "éclairage nocturne", "mode nuit"]),
    ("display-advancedgraphics", &["graphics", "gpu", "graphiques"]),
    ("sound", &["sound", "audio", "volume", "speaker", "microphone volume", "son"]),
    ("apps-volume", &["volume mixer", "app volume", "mélangeur de volume"]),
    ("notifications", &["notification", "notifications"]),
    ("quiethours", &["focus", "do not disturb", "concentration", "ne pas déranger"]),
    ("powersleep", &["power", "sleep", "power and sleep", "alimentation", "mise en veille"]),
    ("storagesense", &["storage", "disk space", "stockage"]),
    ("multitasking", &["multitasking", "snap", "multitâche"]),
    ("clipboard", &["clipboard", "presse-papiers"]),
    ("about", &[
        "about this pc", "pc info", "system info", "about my pc", "informations système",
        "à propos du pc",
    ]),
    ("bluetooth", &["bluetooth"]),
    ("connecteddevices", &["devices", "connected devices", "appareils", "périphériques"]),
    ("printers", &["printer", "printers", "scanner", "imprimante", "imprimantes"]),
    ("mousetouchpad", &["mouse", "cursor speed", "souris"]),
    ("typing", &["typing", "keyboard", "autocorrect", "saisie", "clavier"]),
    ("usb", &["usb"]),
    ("network-status", &["network", "internet", "réseau"]),
    ("network-wifi", &["wifi", "wi-fi", "wi fi"]),
    ("network-ethernet", &["ethernet"]),
    ("network-vpn", &["vpn"]),
    ("network-airplanemode", &["airplane mode", "flight mode", "mode avion"]),
    ("network-mobilehotspot", &[
        "hotspot", "mobile hotspot", "point d'accès", "partage de connexion",
    ]),
    ("personalization", &["personalization", "personalisation", "personnalisation"]),
    ("personalization-background", &[
        "wallpaper", "background", "desktop background", "fond d'écran", "arrière-plan",
    ]),
    ("personalization-colors", &[
        "color", "colors", "colour", "colours", "dark mode", "light mode", "couleurs",
        "mode sombre", "mode clair",
    ]),
    ("themes", &["theme", "themes", "thèmes", "thème"]),
    ("lockscreen", &["lock screen", "écran de verrouillage"]),
    ("personalization-start", &["start menu", "menu démarrer"]),
    ("taskbar", &["taskbar", "barre des tâches"]),
    ("fonts", &["font", "fonts", "polices"]),
    ("appsfeatures", &[
        "app", "apps", "installed apps", "applications", "applications installées",
    ]),
    ("defaultapps", &[
        "default app", "default apps", "default browser", "applications par défaut",
        "navigateur par défaut",
    ]),
    ("startupapps", &["startup", "startup apps", "démarrage", "applications au démarrage"]),
    ("yourinfo", &["account", "my account", "compte", "mon compte"]),
    ("signinoptions", &["sign-in options", "windows hello", "options de connexion"]),
    ("dateandtime", &[
        "date and time", "time", "clock", "time zone", "date et heure", "heure", "fuseau horaire",
    ]),
    ("regionlanguage", &["language", "region", "keyboard language", "langue", "région"]),
    ("speech", &["speech", "voix"]),
    ("gaming-gamemode", &["game mode", "gaming", "mode jeu", "jeux"]),
    ("gaming-captures", &["capture", "captures"]),
    ("easeofaccess", &["accessibility", "accessibilité"]),
    ("easeofaccess-display", &["text size", "taille du texte"]),
    ("easeofaccess-mousepointer", &[
        "mouse pointer", "pointer size", "cursor size", "pointeur", "curseur",
    ]),
    ("easeofaccess-colorfilter", &[
        "color filter", "color filters", "colour filters", "filtres de couleur",
    ]),
    ("easeofaccess-highcontrast", &["contrast", "high contrast", "contrast themes", "contraste"]),
    ("easeofaccess-visualeffects", &[
        "animation", "animations", "visual effects", "effets visuels",
    ]),
    ("privacy", &["privacy", "confidentialité"]),
    ("privacy-microphone", &["microphone", "microphone access", "micro"]),
    ("privacy-webcam", &["camera", "camera access", "webcam", "caméra"]),
    ("privacy-location", &["location", "localisation"]),
    ("windowsupdate", &["windows update", "windows updates", "mises à jour windows"]),
    ("windowsdefender", &[
        "windows security", "windows defender", "antivirus", "sécurité windows",
    ]),
    ("recovery", &["recovery", "récupération"]),
    ("display-advanced", &["refresh rate", "advanced display", "fréquence d'écran"]),
    ("sound-devices", &["sound devices", "audio devices", "périphériques audio"]),
    ("network-proxy", &["proxy"]),
    ("activation", &["activation"]),
    ("backup", &["backup", "windows backup", "sauvegarde"]),
    ("developers", &["developer", "developer mode", "développeur"]),
    ("otherusers", &["other users", "family", "autres utilisateurs", "famille"]),
    ("emailandaccounts", &["email accounts", "comptes de messagerie"]),
    ("autoplay", &["autoplay", "lecture automatique"]),
    ("optionalfeatures", &["optional features", "fonctionnalités facultatives"]),
    ("windowsupdate-history", &["update history", "historique des mises à jour"]),
    ("easeofaccess-keyboard", &["sticky keys", "on-screen keyboard", "touches rémanentes"]),
    ("easeofaccess-closedcaptioning", &["captions", "subtitles", "sous-titres"]),
    ("easeofaccess-audio", &["mono audio", "audio mono"]),
    ("troubleshoot", &["troubleshoot", "troubleshooting", "dépannage"]),
];
const SCROLL_DOWN: &[&str] = &[
    "scroll down",
    "scroll",
    "page down",
    "down a page",
    "descends",
    "défile vers le bas",
    "plus bas",
];
const SCROLL_UP: &[&str] = &[
    "scroll up",
    "page up",
    "up a page",
    "remonte",
    "défile vers le haut",
    "plus haut",
];
pub(crate) const SWITCH: &[&str] = &["switch to ", "passe à ", "va sur "];
pub(crate) const CLICK: &[&str] = &[
    "click on ",
    "click ",
    "press ",
    "clique sur ",
    "appuie sur ",
];
pub(crate) const GO_TO: &[&str] = &["go to ", "visit ", "take me to ", "va à ", "visite "];
pub(crate) const OPEN: &[&str] = &[
    "open up ",
    "open ",
    "launch ",
    "start ",
    "ouvre ",
    "lance ",
    "démarre ",
];
const ARTICLES: &[&str] = &[
    "the app ",
    "l'app ",
    "l'application ",
    "the ",
    "my ",
    "le ",
    "la ",
    "les ",
    "l'",
    "mon ",
    "ma ",
    "mes ",
];

/// What was said without its capitals, end mark and polite words.
pub fn spoken(task: &str) -> String {
    let mut said = normalize(task).replace('’', "'");
    let bare = |text: &str| {
        text.trim()
            .trim_matches([',', '.', '!', '?', '…'])
            .trim()
            .to_string()
    };
    said = bare(&said);
    for end in [" please", " s'il te plaît", " s'il vous plaît", " stp"] {
        if let Some(rest) = said.strip_suffix(end) {
            said = bare(rest);
        }
    }
    for start in ["please ", "can you ", "could you ", "peux-tu ", "tu peux "] {
        if let Some(rest) = said.strip_prefix(start) {
            said = bare(rest);
        }
    }
    said
}

pub(crate) fn after<'a>(said: &'a str, starts: &[&str]) -> Option<&'a str> {
    starts
        .iter()
        .find_map(|start| said.strip_prefix(start))
        .map(str::trim)
        .filter(|rest| !rest.is_empty())
}

pub(crate) fn without_article(name: &str) -> &str {
    let name = after(name, ARTICLES).unwrap_or(name);
    name.strip_suffix(" app").unwrap_or(name)
}

/// Names of keys that are more than one word, or that Echo calls otherwise.
const KEYS: &[(&str, &str)] = &[
    ("page down", "pagedown"),
    ("page up", "pageup"),
    ("page suivante", "pagedown"),
    ("page précédente", "pageup"),
    ("arrow", ""),
    ("flèche", ""),
    ("the", ""),
    ("key", ""),
    ("la", ""),
    ("touche", ""),
    ("plus", ""),
    ("and", ""),
    ("windows", "win"),
    ("control", "ctrl"),
    ("contrôle", "ctrl"),
    ("maj", "shift"),
    ("majuscule", "shift"),
    ("delete", "del"),
    ("suppr", "del"),
    ("entrée", "enter"),
    ("espace", "space"),
    ("échap", "escape"),
    ("tabulation", "tab"),
    ("haut", "up"),
    ("bas", "down"),
    ("gauche", "left"),
    ("droite", "right"),
    ("début", "home"),
    ("fin", "end"),
];
const NUMBERS: &[(&str, usize)] = &[
    ("one", 1),
    ("two", 2),
    ("to", 2),
    ("three", 3),
    ("four", 4),
    ("for", 4),
    ("five", 5),
    ("six", 6),
    ("seven", 7),
    ("eight", 8),
    ("nine", 9),
    ("ten", 10),
    ("un", 1),
    ("deux", 2),
    ("trois", 3),
    ("quatre", 4),
    ("cinq", 5),
    ("sept", 7),
    ("huit", 8),
    ("neuf", 9),
    ("dix", 10),
];
const TAB: &[&str] = &[
    "switch to tab ",
    "go to tab ",
    "open tab ",
    "tab number ",
    "tab ",
    "va à l'onglet ",
    "onglet numéro ",
    "onglet ",
];
/// Where a search can go, and the address that shows its results.
const ENGINES: &[(&[&str], &str)] = &[
    (
        &["google maps", "maps"],
        "https://www.google.com/maps/search/",
    ),
    (
        &["google images", "images"],
        "https://www.google.com/search?udm=2&q=",
    ),
    (
        &[
            "google",
            "the web",
            "the internet",
            "internet",
            "le web",
            "web",
        ],
        "https://www.google.com/search?q=",
    ),
    (
        &["youtube", "you tube"],
        "https://www.youtube.com/results?search_query=",
    ),
    (
        &["wikipedia", "wikipédia"],
        "https://www.wikipedia.org/search-redirect.php?search=",
    ),
    (&["amazon"], "https://www.amazon.com/s?k="),
    (&["github", "git hub"], "https://github.com/search?q="),
    (&["reddit"], "https://www.reddit.com/search/?q="),
    (&["netflix"], "https://www.netflix.com/search?q="),
    (&["twitch"], "https://www.twitch.tv/search?term="),
    (&["spotify"], "https://open.spotify.com/search/"),
    (&["steam"], "https://store.steampowered.com/search/?term="),
    (&["ebay"], "https://www.ebay.com/sch/i.html?_nkw="),
    (&["pinterest"], "https://www.pinterest.com/search/pins/?q="),
    (&["soundcloud"], "https://soundcloud.com/search?q="),
    (
        &["stack overflow", "stackoverflow"],
        "https://stackoverflow.com/search?q=",
    ),
    (&["vinted"], "https://www.vinted.fr/catalog?search_text="),
    (
        &["leboncoin", "le bon coin"],
        "https://www.leboncoin.fr/recherche?text=",
    ),
];
/// Google's code for a language, by its English and French name.
const LANGUAGES: &[(&str, &[&str])] = &[
    ("fr", &["french", "français"]),
    ("en", &["english", "anglais"]),
    ("es", &["spanish", "espagnol"]),
    ("de", &["german", "allemand"]),
    ("it", &["italian", "italien"]),
    ("pt", &["portuguese", "portugais"]),
    ("ja", &["japanese", "japonais"]),
    ("ko", &["korean", "coréen"]),
    ("zh-CN", &["chinese", "chinois"]),
    ("ar", &["arabic", "arabe"]),
    ("ru", &["russian", "russe"]),
    ("nl", &["dutch", "néerlandais"]),
];
const TRANSLATE: &[&str] = &[
    "translate ",
    "how do you say ",
    "how do i say ",
    "traduis ",
    "comment dit-on ",
    "comment on dit ",
];
const DIRECTIONS: &[&str] = &[
    "directions to ",
    "get directions to ",
    "give me directions to ",
    "how do i get to ",
    "itinéraire vers ",
    "itinéraire pour ",
    "comment aller à ",
];
const SEARCH: &[&str] = &[
    "search for ",
    "search ",
    "look up ",
    "look for ",
    "find ",
    "play ",
    "watch ",
    "cherche ",
    "recherche ",
    "trouve ",
    "mets ",
    "joue ",
    "regarde ",
];

fn number(word: &str) -> Option<usize> {
    word.parse().ok().or_else(|| {
        NUMBERS
            .iter()
            .find(|(name, _)| *name == word)
            .map(|(_, number)| *number)
    })
}

/// "scroll down three times" as what to do and how often, ten times at most.
fn repeated(said: &str) -> (&str, usize) {
    for (end, count) in [(" twice", 2), (" again", 1), (" encore", 1)] {
        if let Some(what) = said.strip_suffix(end) {
            return (what, count);
        }
    }
    [" times", " time", " fois"]
        .iter()
        .find_map(|end| said.strip_suffix(end)?.rsplit_once(' '))
        .and_then(|(what, count)| Some((what, number(count)?)))
        .filter(|(_, count)| (1..=10).contains(count))
        .unwrap_or((said, 1))
}

/// The line for a known phrase, once for each time it was asked for.
pub(crate) fn phrase_lines(said: &str, context: &PlanContext) -> Option<String> {
    let (what, count) = repeated(said);
    let line = phrase_line(what, context)?;
    // Closing asks each time, so it is never one of many.
    if count > 1 && ["press ctrl+w", "press alt+f4", "press win+ctrl+f4"].contains(&line.as_str()) {
        return None;
    }
    Some(vec![line; count].join("\n"))
}

fn phrase_line(said: &str, context: &PlanContext) -> Option<String> {
    let (scroll, part) = [" a little", " a bit", " a little bit", " un peu"]
        .iter()
        .find_map(|end| said.strip_suffix(end))
        .map_or((said, 3), |said| (said, 1));
    for (phrases, key, way) in [(SCROLL_DOWN, "pagedown", 1), (SCROLL_UP, "pageup", -1)] {
        if phrases.contains(&scroll) {
            // Most of a page, in the middle of the screen.
            return Some(match (context.frame_width, context.frame_height) {
                (Some(width), Some(height)) if width > 1 && height > 1 => format!(
                    "scroll {} {} 0 {}",
                    width / 2,
                    height / 2,
                    way * i64::from(height) * part / 4
                ),
                _ => format!("press {key}"),
            });
        }
    }
    if let Some(tab) = after(said, TAB).and_then(number) {
        return (1..=8).contains(&tab).then(|| format!("press ctrl+{tab}"));
    }
    PHRASES
        .iter()
        .find(|(_, phrases)| phrases.contains(&said))
        .map(|(line, _)| here(line))
}

/// The line for the desktop this runs on.
fn here(line: &str) -> String {
    #[cfg(target_os = "linux")]
    return crate::linux::keys::here(line);
    #[cfg(not(target_os = "linux"))]
    line.into()
}

/// "press control s" as the line for that key. None when it names no key, such
/// as "press Save", which is a button.
pub(crate) fn key_press(said: &str) -> Option<String> {
    let mut keys = format!(
        " {} ",
        after(said, &["press ", "hit ", "appuie sur "])?.replace('+', " ")
    );
    for (name, key) in KEYS {
        keys = keys.replace(&format!(" {name} "), &format!(" {key} "));
    }
    let combo = keys.split_whitespace().collect::<Vec<_>>().join("+");
    parse_combo(&combo, true)?;
    Some(format!("press {combo}"))
}

/// The words after "type", as they were said. None when more than typing was
/// asked for, such as "type hello and press enter".
pub(crate) fn typed_text(task: &str) -> Option<String> {
    let said = spoken(task);
    let first = ["type ", "tape "]
        .iter()
        .find(|start| said.starts_with(*start))?
        .trim();
    let words: Vec<&str> = task.split_whitespace().collect();
    let start = words
        .iter()
        .position(|word| word.eq_ignore_ascii_case(first))?;
    let text = words[start + 1..].join(" ");
    let lower = format!(" {} ", text.to_lowercase());
    if [
        " and press ",
        " and hit ",
        " and send ",
        " and click ",
        " then ",
        " in the ",
        " into ",
        " et appuie ",
        " et envoie ",
        " puis ",
        " dans ",
    ]
    .iter()
    .any(|more| lower.contains(more))
        || lower.starts_with(" of ")
        || lower.starts_with(" sur ")
        || text.chars().count() > 500
    {
        return None;
    }
    // Speech recognition ends every request with a full stop.
    let text = text.strip_suffix('.').unwrap_or(&text);
    (!text.is_empty()).then(|| text.to_string())
}

/// The address a person asked for in words: a page of Windows Settings, the
/// results of a web search, or "example dot com". Made only from what was
/// said, so the safety gate need not ask if it was.
pub(crate) fn spoken_link(said: &str) -> Option<String> {
    settings_page(said)
        .or_else(|| web_search(said))
        .or_else(|| translation(said))
        .or_else(|| {
            let place = after(said, DIRECTIONS)?;
            link_with("https://www.google.com/maps/dir/?api=1&destination=", place)
        })
        .or_else(|| spoken_address(said))
}

fn settings_page(said: &str) -> Option<String> {
    let name = after(said, OPEN)
        .or_else(|| after(said, GO_TO))
        .or_else(|| after(said, &["show me ", "show ", "affiche ", "montre "]))
        .unwrap_or(said);
    let name = after(name, ARTICLES).unwrap_or(name);
    let page = name.strip_suffix(" settings").or_else(|| {
        let rest = after(name, &["paramètres ", "réglages "])?;
        Some(
            after(
                rest,
                &["de la ", "de l'", "du ", "des ", "de ", "d'", "windows "],
            )
            .unwrap_or(rest),
        )
    })?;
    let bare = page.strip_prefix("windows ").unwrap_or(page);
    SETTINGS
        .iter()
        .find(|(_, names)| names.contains(&page) || names.contains(&bare))
        .map(|(page, _)| format!("ms-settings:{page}"))
}

fn web_search(said: &str) -> Option<String> {
    let engine = |name: &str| {
        ENGINES
            .iter()
            .find(|(names, _)| names.contains(&name))
            .map(|(_, address)| *address)
    };
    let (address, what) = if let Some(what) = after(said, &["google "]) {
        (engine("google")?, what)
    } else {
        let what = after(said, SEARCH)?;
        // "cats on youtube", then "youtube for cats" and "sur youtube cats".
        let ends = [" on ", " sur ", " in ", " dans "]
            .iter()
            .find_map(|on| what.rsplit_once(on))
            .and_then(|(what, name)| Some((engine(name)?, what)));
        let starts = || {
            let rest = after(what, &["on ", "sur ", "dans "]).unwrap_or(what);
            ENGINES
                .iter()
                .flat_map(|(names, address)| names.iter().map(move |name| (*name, *address)))
                .find_map(|(name, address)| {
                    let rest = rest.strip_prefix(name)?.strip_prefix(' ')?;
                    let named = after(rest, &["for ", "pour "]);
                    // "search google cats", but not "find internet bills".
                    let what = named.or((rest.len() < what.len() && what.starts_with("sur ")
                        || said.starts_with("search "))
                    .then_some(rest))?;
                    Some((address, what))
                })
        };
        let looked_up = || Some((engine("google")?, after(said, &["look up "])?));
        ends.or_else(starts).or_else(looked_up)?
    };
    link_with(address, what)
}

/// "translate good night into French" on Google Translate.
fn translation(said: &str) -> Option<String> {
    let (what, name) = [" to ", " into ", " in ", " en "]
        .iter()
        .filter_map(|join| after(said, TRANSLATE)?.rsplit_once(join))
        .find(|(_, name)| LANGUAGES.iter().any(|(_, names)| names.contains(name)))?;
    let (code, _) = LANGUAGES.iter().find(|(_, names)| names.contains(&name))?;
    let address = format!("https://translate.google.com/?sl=auto&op=translate&tl={code}&text=");
    link_with(&address, what)
}

fn link_with(address: &str, what: &str) -> Option<String> {
    let mut link = address.to_string();
    for byte in what.trim().bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            link.push(char::from(byte));
        } else {
            link.push_str(&format!("%{byte:02X}"));
        }
    }
    link_url(&link).ok().flatten()
}

fn spoken_address(said: &str) -> Option<String> {
    let name = after(said, OPEN).or_else(|| after(said, GO_TO))?;
    let address = name.replace(" dot ", ".").replace(" point ", ".");
    (address != name && bare_web_address(&address).is_some()).then_some(address)
}

/// True for words that are a command to Echo even without its name first.
pub fn is_command(text: &str) -> bool {
    let said = spoken(text);
    if phrase_lines(&said, &PlanContext::default()).is_some()
        || spoken_link(&said).is_some()
        || typed_text(text).is_some()
        || key_press(&said).is_some()
        || crate::results::request(&said).is_some()
        || crate::guide::is_clear(text)
    {
        return true;
    }
    if after(&said, GO_TO).is_some_and(|name| apps::target(name, &[]).is_some()) {
        return true;
    }
    // Paths, saved setups and "start ..." belong to JARVIS.
    after(&said, &["open ", "launch ", "ouvre ", "lance "]).is_some_and(|name| {
        !name.contains(['\\', '/', ':'])
            && !name.split(' ').any(|word| {
                ["setup", "project", "workspace", "projet", "espace", "macro"].contains(&word)
            })
    })
}

/// First words of a step, so "open Notepad and type hello" holds two and
/// "open Command and Conquer" one.
#[rustfmt::skip]
const VERBS: &[&str] = &[
    "open", "launch", "start", "close", "type", "write", "click", "press", "hit", "scroll", "go",
    "search", "look", "find", "play", "pause", "select", "copy", "paste", "save", "turn", "set",
    "make", "put", "create", "add", "send", "delete", "move", "minimize", "maximize", "show",
    "tell", "say", "read", "switch", "ouvre", "lance", "démarre", "ferme", "tape", "écris",
    "clique", "appuie", "va", "cherche", "trouve", "mets", "joue", "sélectionne", "copie",
    "colle", "enregistre", "crée", "ajoute", "envoie", "supprime", "déplace", "montre", "dis",
    "passe",
];
pub(crate) const NEXT: &[&str] = &["and", "then", "et", "puis", "ensuite"];

pub(crate) fn bare(word: &str) -> String {
    word.trim_matches([',', '.', '!', '?', '…']).to_lowercase()
}

pub(crate) fn is_verb(word: &str) -> bool {
    VERBS.contains(&bare(word).as_str())
}

/// The first step of a request that goes on, and the rest: "open Notepad" and
/// "type hello". Only when the next step has begun, so the first is complete.
/// The rest is empty after "open Notepad and".
pub(crate) fn first_step(text: &str) -> Option<(String, String)> {
    let words: Vec<&str> = text.split_whitespace().collect();
    (2..words.len()).find_map(|at| {
        let joined = NEXT.contains(&bare(words[at]).as_str());
        if !joined && !words[at - 1].ends_with([',', '.']) {
            return None;
        }
        let rest = &words[at..];
        let skip = rest
            .iter()
            .take_while(|word| NEXT.contains(&bare(word).as_str()))
            .count();
        let rest = rest[skip..].join(" ");
        let next = match rest.split(' ').next() {
            Some("") | None => joined,
            Some(word) => is_verb(word) || correction(&rest).is_some(),
        };
        next.then(|| {
            let step = words[..at].join(" ");
            (step.trim_end_matches([',', '.']).to_string(), rest)
        })
    })
}

/// True while a request may still turn out to begin with a step that can run
/// before the person has finished: opening something.
pub fn may_open_first(text: &str) -> bool {
    let said = spoken(text);
    OPEN.iter().any(|open| said.starts_with(open.trim())) && first_step(text).is_none()
}

/// Stands between a request and what the person said to change it.
pub(crate) const CHANGED: &str = "\nThe person then said: ";

/// What starts a change to the request before it: "no wait, make that four".
const CHANGE: &[&str] = &[
    "no",
    "wait",
    "hold on",
    "actually",
    "sorry",
    "oops",
    "i mean",
    "i meant",
    "non",
    "attends",
    "en fait",
    "pardon",
    "je veux dire",
    "je voulais dire",
];

/// Changes that need no such start.
const CHANGE_IT: &[&str] = &[
    "make that ",
    "make it ",
    "change that to ",
    "change it to ",
    "not ",
    "instead ",
    "plutôt ",
    "mets plutôt ",
];

/// The words after "no wait," when this changes the request before it. A
/// question to JARVIS is no change.
pub fn correction(text: &str) -> Option<String> {
    if crate::waits::request(text).is_some() {
        return None;
    }
    let said = spoken(text);
    let mut rest = said.as_str();
    while let Some(after) = CHANGE.iter().find_map(|start| {
        rest.strip_prefix(start)
            .filter(|after| after.starts_with([' ', ',', '.', '!', '…']))
    }) {
        rest = after.trim_start_matches([' ', ',', '.', '!', '…']);
    }
    let changes = rest != said
        || (!is_command(rest)
            && (CHANGE_IT.iter().any(|start| rest.starts_with(start))
                || rest.ends_with(" instead")
                || rest.ends_with(" plutôt")));
    let asks = [
        "what", "who", "when", "where", "why", "how", "is", "are", "do", "does", "que", "qui",
        "quand", "où", "pourquoi", "comment", "est-ce",
    ]
    .contains(&rest.split([' ', '\'']).next().unwrap_or_default());
    (changes && !asks && !rest.is_empty()).then(|| rest.to_string())
}

/// "Continue" after a pause.
pub fn is_go_on(text: &str) -> bool {
    matches!(
        spoken(text).as_str(),
        "continue"
            | "yes continue"
            | "go on"
            | "carry on"
            | "keep going"
            | "resume"
            | "yes"
            | "oui"
            | "vas-y"
            | "continuer"
            | "reprends"
    ) || crate::guide::is_next(&spoken(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_lines_with_context;
    use crate::risk::LineGate;
    use freefall_gate::Action;
    use freefall_lines::{parse_line, Parsed};

    /// What Echo's rules and the running session's gate say about a line.
    fn verdict(said: &str, line: &str) -> &'static str {
        assert_eq!(check_lines_with_context(line, None).len(), 1, "{line}");
        let Some(Parsed::Command(command)) = parse_line(line, None, None, 0, None, true) else {
            panic!("{line} is not a command");
        };
        match LineGate::for_task(said, None).check(&command, None) {
            Some(verdict) if verdict.action == Action::Deny => "deny",
            Some(_) => "confirm",
            None => "allow",
        }
    }

    #[test]
    fn every_phrase_is_one_valid_line_and_only_closing_asks() {
        let mut seen = std::collections::HashSet::new();
        for (line, phrases) in PHRASES {
            let asks = ["press ctrl+w", "press alt+f4", "press win+ctrl+f4"].contains(line);
            let expected = if asks { "confirm" } else { "allow" };
            for phrase in *phrases {
                assert_eq!(verdict(phrase, line), expected, "{line}");
                assert!(seen.insert(*phrase), "{phrase:?} is listed twice");
                assert_eq!(spoken(phrase), *phrase, "{phrase:?} can never match");
                assert!(is_command(phrase), "{phrase:?}");
            }
        }
        for (page, names) in SETTINGS {
            let link = format!("ms-settings:{page}");
            assert!(link_url(&link).unwrap().is_some(), "{link}");
            for name in *names {
                let found = settings_page(&format!("open {name} settings"));
                assert_eq!(found, Some(link.clone()), "{name:?} is listed twice");
            }
        }
    }

    #[test]
    fn ctrl_alt_shortcuts_still_ask_like_before() {
        for (line, expected) in [
            ("press ctrl+alt+w", "confirm"),
            ("press ctrl+alt+q", "confirm"),
            ("press ctrl+alt+return", "confirm"),
            ("press ctrl+alt+t", "allow"),
        ] {
            assert_eq!(verdict("", line), expected, "LineGate: {line}");
            let checked = check_lines_with_context(line, None);
            assert_eq!(checked.len(), 1, "{line}");
            assert_eq!(checked[0].verdict, expected, "check_lines: {line}");
        }
        // Held modifiers through separate lines are the same chord.
        let Some(Parsed::Command(hold)) = parse_line("hold ctrl", None, None, 0, None, true)
        else {
            panic!("hold ctrl is not a command");
        };
        let mut gate = LineGate::for_task("", None);
        assert!(gate.check(&hold, None).is_none());
        gate.note_ran(&hold, None);
        let Some(Parsed::Command(hold)) = parse_line("hold alt", None, None, 0, None, true)
        else {
            panic!("hold alt is not a command");
        };
        assert!(gate.check(&hold, None).is_none());
        gate.note_ran(&hold, None);
        let Some(Parsed::Command(press)) = parse_line("press w", None, None, 0, None, true)
        else {
            panic!("press w is not a command");
        };
        let checked = gate.check(&press, None).expect("ctrl+alt+w still asks");
        assert_eq!(checked.action, Action::Confirm);
        assert_eq!(checked.reason, "quits or closes: control+option+w");
    }

    #[test]
    fn polite_words_and_punctuation_do_not_matter() {
        for text in [
            "Copy that.",
            "Please copy that!",
            "Can you copy that, please?",
        ] {
            assert_eq!(spoken(text), "copy that", "{text}");
        }
        assert_eq!(spoken("Ferme l’onglet, s'il te plaît."), "ferme l'onglet");
    }

    #[test]
    fn commands_are_told_apart_from_talk_and_from_jarvis_requests() {
        for text in [
            "Scroll down.",
            "Open Spotify",
            "ouvre Obsidian",
            "Copie ça",
            "Go to YouTube",
            "Type see you soon",
            "Bluetooth settings",
        ] {
            assert!(is_command(text), "{text}");
        }
        for text in [
            "What time is it?",
            "open setup coding",
            "ouvre le projet lyfe",
            r"open C:\Users",
            "start echo",
            "search holiday photos",
            "find my internet bills",
            "type of food I like",
            "go to bed",
            "write a poem",
        ] {
            assert!(!is_command(text), "{text}");
        }
    }

    #[test]
    fn a_phrase_can_be_repeated_and_scrolls_can_be_small() {
        let screen = PlanContext {
            frame_width: Some(1000),
            frame_height: Some(800),
            ..Default::default()
        };
        let lines = |said| phrase_lines(said, &screen);
        assert_eq!(
            lines("volume up three times").as_deref(),
            Some("press volumeup\npress volumeup\npress volumeup")
        );
        assert_eq!(
            lines("scroll down a bit").as_deref(),
            Some("scroll 500 400 0 200")
        );
        assert_eq!(lines("remonte 2 fois").unwrap().lines().count(), 2);
        assert_eq!(
            lines("switch to tab three").as_deref(),
            Some("press ctrl+3")
        );
        assert_eq!(lines("onglet 2").as_deref(), Some("press ctrl+2"));
        for said in ["close tab 3 times", "undo 50 times", "tab 9"] {
            assert_eq!(lines(said), None, "{said}");
        }
    }

    #[test]
    fn keys_are_told_apart_from_buttons() {
        for (said, line) in [
            ("press control s", "press ctrl+s"),
            ("press ctrl+shift+t", "press ctrl+shift+t"),
            ("press the windows key", "press win"),
            ("hit page down", "press pagedown"),
            ("press f5", "press f5"),
            ("appuie sur la flèche haut", "press up"),
        ] {
            assert_eq!(key_press(said).as_deref(), Some(line), "{said}");
            assert_eq!(verdict(said, line), "allow", "{line}");
        }
        for said in ["press save", "press the red button", "press"] {
            assert_eq!(key_press(said), None, "{said}");
        }
        // Enter may send something and Delete may remove a file, so they ask.
        let enter = key_press("press enter").unwrap();
        assert_eq!(verdict("press enter", &enter), "confirm");
        let delete = key_press("press delete").unwrap();
        assert_eq!(delete, "press del");
        assert_eq!(verdict("press delete", &delete), "confirm");
    }

    #[test]
    fn typing_keeps_the_words_as_they_were_said() {
        assert_eq!(
            typed_text("Please type See you at 5, Marc.").as_deref(),
            Some("See you at 5, Marc")
        );
        assert_eq!(typed_text("tape Bonjour").as_deref(), Some("Bonjour"));
        for text in [
            "type hello and press enter",
            "type hello in the search box",
            "type of food",
            "type",
        ] {
            assert_eq!(typed_text(text), None, "{text}");
        }
    }

    #[test]
    fn searches_settings_and_addresses_become_one_link() {
        let google = "https://www.google.com/search?q=";
        let youtube = "https://www.youtube.com/results?search_query=";
        for (said, link) in [
            ("google cute cats", format!("{google}cute%20cats")),
            ("look up lfm 3", format!("{google}lfm%203")),
            (
                "search the web for cats & dogs",
                format!("{google}cats%20%26%20dogs"),
            ),
            ("search for lo-fi on youtube", format!("{youtube}lo-fi")),
            ("play daft punk on youtube", format!("{youtube}daft%20punk")),
            ("search youtube for lo-fi", format!("{youtube}lo-fi")),
            ("cherche sur youtube café", format!("{youtube}caf%C3%A9")),
            (
                "cherche la météo sur google",
                format!("{google}la%20m%C3%A9t%C3%A9o"),
            ),
            (
                "open the bluetooth settings",
                "ms-settings:bluetooth".into(),
            ),
            ("open windows sound settings", "ms-settings:sound".into()),
            (
                "ouvre les paramètres de l'écran",
                "ms-settings:display".into(),
            ),
            ("go to example dot com", "example.com".into()),
            (
                "translate good night into french",
                "https://translate.google.com/?sl=auto&op=translate&tl=fr&text=good%20night".into(),
            ),
            (
                "comment dit-on chat en japonais",
                "https://translate.google.com/?sl=auto&op=translate&tl=ja&text=chat".into(),
            ),
            (
                "directions to gare de lyon",
                "https://www.google.com/maps/dir/?api=1&destination=gare%20de%20lyon".into(),
            ),
            (
                "search steam for hades",
                "https://store.steampowered.com/search/?term=hades".into(),
            ),
        ] {
            assert_eq!(spoken_link(said).as_ref(), Some(&link), "{said}");
            let line = format!("open \"{link}\"");
            assert_eq!(verdict(said, &line), "allow", "{said}");
            assert_eq!(verdict("tidy my desktop", &line), "confirm", "{said}");
        }
        for said in [
            "search holiday photos",
            "find my internet bills",
            "open spotify",
            "open echo settings",
            "translate this page",
            "translate the menu to plain words",
        ] {
            assert_eq!(spoken_link(said), None, "{said}");
        }
    }

    #[test]
    fn a_change_of_mind_is_told_from_a_new_request() {
        for (said, rest) in [
            ("No wait, make that four.", "make that four"),
            ("Actually, the blue one", "the blue one"),
            ("Make it five people", "make it five people"),
            ("Non, attends, mets-en quatre", "mets-en quatre"),
            ("no, open calculator", "open calculator"),
            ("The second one instead", "the second one instead"),
        ] {
            assert_eq!(correction(said).as_deref(), Some(rest), "{said}");
        }
        for said in [
            "no",
            "wait",
            "make it bold",
            "make it bigger",
            "open notepad",
            "note this down",
            "Actually, what's the time?",
            "nonstop music",
        ] {
            assert_eq!(correction(said), None, "{said}");
        }
    }
}
