// OpenSoni loads this into KWin while per-app profiles are on and unloads it
// afterwards. It reports which app the active window belongs to, nothing else.
function report(window) {
    var app = window ? String(window.desktopFileName || window.resourceClass || "") : "";
    callDBus(
        "@SERVICE@",
        "/io/github/opensoni/Foreground",
        "io.github.opensoni.Foreground",
        "Focused",
        app
    );
}

if (workspace.windowActivated) {
    // Plasma 6
    workspace.windowActivated.connect(report);
    report(workspace.activeWindow);
} else {
    // Plasma 5
    workspace.clientActivated.connect(report);
    report(workspace.activeClient);
}
