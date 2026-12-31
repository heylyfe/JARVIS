// The part of Echo inside KWin, the only one that knows where the windows are on Wayland. It runs only while Echo works.
// It says what is on the screen whenever that changed, and the answer may name a window to bring forward.
// `shown`, `surface` and the idea come from skydive-linux (https://github.com/omerdeb/skydive-linux) and Versailles
// (https://github.com/graseeel/Versailles), Apache-2.0, changed: see docs/THIRD_PARTY.md.
const box = r => [r.x, r.y, r.width, r.height];

function shown(w) {
    return !w.minimized && !w.hidden && w.frameGeometry.width > 1 && w.frameGeometry.height > 1
        && (w.onAllDesktops || w.desktops.indexOf(workspace.currentDesktop) >= 0)
        && (w.activities.length === 0 || w.activities.indexOf(workspace.currentActivity) >= 0);
}

/** What its program counts from: the inside of the title bar KWin draws, or the shadow the program draws around itself. */
function surface(w) {
    const frame = w.frameGeometry, client = w.clientGeometry;
    return client.height < frame.height || client.width < frame.width ? client : w.bufferGeometry;
}

function look() {
    return JSON.stringify({
        windows: workspace.stackingOrder.slice().reverse().filter(shown).map(w => ({
            id: String(w.internalId), pid: w.pid, title: w.captionNormal, app: w.desktopFileName || w.resourceClass,
            frame: box(w.frameGeometry), inside: String(w).indexOf("X11Window") >= 0 ? null : box(surface(w)),
            front: w.active, shell: w.desktopWindow || w.dock,
        })),
        screens: workspace.screenOrder.map(s => ({name: s.name, frame: box(s.geometry), scale: s.devicePixelRatio})),
        pointer: [workspace.cursorPos.x, workspace.cursorPos.y],
    });
}

let last = "", quiet = 0;
const timer = new QTimer();
timer.interval = 40;
timer.timeout.connect(() => {
    const now = look();
    // Also when nothing changed, every second: Echo then knows this still runs.
    if (now === last && ++quiet < 25) return;
    last = now;
    quiet = 0;
    callDBus("@NAME@", "/org/lyfeos/Echo", "org.lyfeos.Echo", "Look", now, id => {
        const window = id && workspace.stackingOrder.filter(w => String(w.internalId) === id)[0];
        if (window) workspace.activeWindow = window;
    });
});
timer.start();
