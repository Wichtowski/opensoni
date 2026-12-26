// OpenSoni loads this into KWin while per-app profiles are on and unloads it
// afterwards. It reports which app the active window belongs to, nothing else.
function report() {
    // Plasma 6, or else Plasma 5
    var window = workspace.windowActivated ? workspace.activeWindow : workspace.activeClient;
    // A dialog belongs to the window it was opened from, even when another
    // program shows it, as with file pickers. Windows can also belong to each
    // other, and an endless loop in here would freeze the desktop.
    for (var steps = 0; steps < 10 && window && window.transientFor; steps++) {
        window = window.transientFor;
    }
    var app = "";
    if (window && !window.desktopWindow) {
        // Panels and menus only borrow the focus from the app, and so does
        // KRunner, whose window is a normal one that Alt+Tab leaves out.
        if (!window.normalWindow || window.skipSwitcher) {
            return;
        }
        app = String(window.desktopFileName || window.resourceClass || "");
    }
    callDBus(
        "@SERVICE@",
        "/io/github/opensoni/Foreground",
        "io.github.opensoni.Foreground",
        "Focused",
        app
    );
}

// On the way from one window to the next, KWin can say that none is active.
// So this looks once KWin is done.
var settled = new QTimer();
settled.interval = 0;
settled.singleShot = true;
settled.timeout.connect(report);
(workspace.windowActivated || workspace.clientActivated).connect(function () {
    settled.start();
});
report();
