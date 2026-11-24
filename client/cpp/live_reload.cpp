// The live mode of the window (cargo feature `qml-live`, `scripts/live.ps1`): an edit to a
// QML file shows in the open window about a second later, without a rebuild.
//
// How: the QML modules Asobia.App and Asobia.Kit live in the exe's resources (qrc). Here they
// are laid out on disk in the very same shape (the "mirror"), with the QML files taken from the
// source folder instead, and the engine imports them from there. Everything else stays in the
// exe: the Rust and C++ types, shaders, fonts and translations (QML names them by absolute
// `qrc:/` URLs). A timer looks at the source files four times a second; after a change the
// changed files are copied over, the new Main.qml is compiled in a scratch engine first, and
// only when it compiles is the window made anew: same place and size, same page (Main.qml's
// liveState and liveRestore), and without taking the focus when it did not have it.
//
// Only QML files the modules list are watched: a new file, Rust, C++, shaders or new strings
// still need a build. Never part of a build that leaves this computer: the feature is off by
// default (release, smoke test, CI).
#include <QtCore/QDateTime>
#include <QtCore/QDir>
#include <QtCore/QDirIterator>
#include <QtCore/QElapsedTimer>
#include <QtCore/QFile>
#include <QtCore/QFileInfo>
#include <QtCore/QHash>
#include <QtCore/QPointer>
#include <QtCore/QSet>
#include <QtCore/QTimer>
#include <QtCore/QVariant>
#include <QtGui/QGuiApplication>
#include <QtQml/QQmlComponent>
#include <QtQml/QQmlContext>
#include <QtQml/QQmlApplicationEngine>
#include <QtQml/QQmlEngine>
#include <QtQml/QQmlError>
#include <QtQuick/QQuickWindow>
#include <cstdio>

namespace {

// A QML module as the build lays it out: its folder in the resources (and in the mirror) and
// the folder of its sources, relative to the client folder.
struct Module
{
    const char *path;    // "Asobia/App": under :/qt/qml/ and under the mirror
    const char *sources; // "" for the app, "kit" for the design system
};
constexpr Module kModules[] = {{"Asobia/App", ""}, {"Asobia/Kit", "kit"}};

constexpr int kPollMs = 250;   // how often the sources are looked at
constexpr int kSettleMs = 150; // an editor may write a file in several steps

void say(const QString &text)
{
    std::fprintf(stderr, "live: %s\n", text.toUtf8().constData());
    std::fflush(stderr);
}

// The module's qmldir from the resources, without its `prefer` line (which would send the
// engine back into the resources), and the QML files it lists (paths relative to the module).
struct Qmldir
{
    QByteArray text;
    QStringList files;
};

bool readQmldir(const QString &resourceDir, Qmldir *out)
{
    QFile file(resourceDir + QStringLiteral("/qmldir"));
    if (!file.open(QIODevice::ReadOnly))
        return false;
    const QList<QByteArray> lines = file.readAll().split('\n');
    for (const QByteArray &raw : lines) {
        const QByteArray line = raw.trimmed();
        if (line.startsWith("prefer "))
            continue;
        out->text += line + '\n';
        // "Name 1.0 qml/Name.qml" or "singleton Name 1.0 qml/Name.qml"
        const QList<QByteArray> words = line.simplified().split(' ');
        if (!words.isEmpty() && words.last().endsWith(".qml"))
            out->files << QString::fromUtf8(words.last());
    }
    return true;
}

bool writeFile(const QString &path, const QByteArray &bytes)
{
    QDir().mkpath(QFileInfo(path).absolutePath());
    QFile file(path);
    if (!file.open(QIODevice::WriteOnly | QIODevice::Truncate))
        return false;
    return file.write(bytes) == bytes.size();
}

// Copies `from` (a resource or a file) over `to`. Files copied out of the resources come out
// read-only, which would stop the next copy; written through bytes they stay writable.
bool copyFile(const QString &from, const QString &to)
{
    QFile file(from);
    if (!file.open(QIODevice::ReadOnly))
        return false;
    return writeFile(to, file.readAll());
}

QDateTime stamp(const QString &path)
{
    return QFileInfo(path).lastModified();
}

class LiveReload
{
public:
    LiveReload(QQmlEngine *engine, const QString &source, const QString &mirror)
        : engine(engine), source(QDir::cleanPath(source)), mirror(QDir::cleanPath(mirror))
    {
    }

    bool start()
    {
        if (!buildMirror())
            return false;
        engine->addImportPath(mirror);
        if (!load(QVariant(), false))
            return false;
        say(QStringLiteral("watching %1 QML files; edits show in the window").arg(watched.size()));
        QObject::connect(&poll, &QTimer::timeout, [this] { look(); });
        poll.start(kPollMs);
        settle.setSingleShot(true);
        settle.setInterval(kSettleMs);
        QObject::connect(&settle, &QTimer::timeout, [this] { reload(); });
        return true;
    }

private:
    // One watched file: where it is in the sources and in the mirror, and when it last changed.
    struct Watched
    {
        QString name; // relative to the client folder, for messages
        QString mirror;
        QDateTime changed;
    };

    bool buildMirror()
    {
        for (const Module &module : kModules) {
            const QString path = QString::fromUtf8(module.path);
            const QString resources = QStringLiteral(":/qt/qml/") + path;
            const QString target = mirror + QLatin1Char('/') + path;
            Qmldir qmldir;
            if (!readQmldir(resources, &qmldir)) {
                say(QStringLiteral("no qmldir of %1 in the exe").arg(path));
                return false;
            }
            // Everything the module carries (its qmltypes, anything QML names relatively)...
            QDirIterator it(resources, QDir::Files, QDirIterator::Subdirectories);
            while (it.hasNext()) {
                const QString file = it.next();
                const QString relative = file.mid(resources.size() + 1);
                if (relative != QStringLiteral("qmldir") && !copyFile(file, target + QLatin1Char('/') + relative)) {
                    say(QStringLiteral("could not copy %1 into the mirror").arg(relative));
                    return false;
                }
            }
            if (!writeFile(target + QStringLiteral("/qmldir"), qmldir.text))
                return false;
            // ...then its QML from the sources, the files to watch.
            const QString sub = QString::fromUtf8(module.sources);
            const QString from = sub.isEmpty() ? source : source + QLatin1Char('/') + sub;
            for (const QString &file : qmldir.files) {
                const QString src = from + QLatin1Char('/') + file;
                Watched w{sub.isEmpty() ? file : sub + QLatin1Char('/') + file,
                          target + QLatin1Char('/') + file, stamp(src)};
                if (!copyFile(src, w.mirror)) {
                    say(QStringLiteral("could not copy %1 (is ASOBIA_QML_LIVE the client folder?)").arg(w.name));
                    return false;
                }
                watched.insert(src, w);
            }
        }
        return true;
    }

    QUrl mainUrl() const
    {
        return QUrl::fromLocalFile(mirror + QStringLiteral("/Asobia/App/qml/Main.qml"));
    }

    // The errors, with mirror paths turned back into the source names.
    void sayErrors(const QList<QQmlError> &errors) const
    {
        for (const QQmlError &error : errors) {
            QString text = error.toString();
            for (const Watched &w : watched)
                text.replace(QUrl::fromLocalFile(w.mirror).toString(), w.name);
            say(text);
        }
    }

    void look()
    {
        for (auto it = watched.begin(); it != watched.end(); ++it) {
            const QDateTime now = stamp(it.key());
            if (now.isValid() && now != it->changed) {
                it->changed = now;
                pending.insert(it.key());
            }
        }
        if (!pending.isEmpty())
            settle.start(); // again on every change: waits until the files stand still
    }

    void reload()
    {
        QStringList names;
        for (const QString &src : std::as_const(pending)) {
            const Watched &w = watched[src];
            if (!copyFile(src, w.mirror))
                say(QStringLiteral("could not copy %1").arg(w.name));
            names << w.name;
        }
        pending.clear();
        names.sort();
        QElapsedTimer took;
        took.start();
        // Compile in a scratch engine first: the window's own cache still holds the old files.
        {
            QQmlEngine scratch;
            scratch.addImportPath(mirror);
            QQmlComponent check(&scratch, mainUrl());
            if (check.isError()) {
                say(QStringLiteral("%1: errors, the window stays as it was").arg(names.join(QStringLiteral(", "))));
                sayErrors(check.errors());
                return;
            }
        }
        QVariant state;
        bool active = false;
        if (window) {
            QMetaObject::invokeMethod(window, "liveState", Q_RETURN_ARG(QVariant, state));
            active = window->isActive();
            geometry = window->geometry();
            states = window->windowStates();
        }
        // The old window goes first (two Backends would both talk to the daemon), and its
        // going must not end the app.
        const bool quitOnLast = QGuiApplication::quitOnLastWindowClosed();
        QGuiApplication::setQuitOnLastWindowClosed(false);
        delete window.data();
        engine->clearSingletons(); // Theme and the rest are made anew too
        engine->clearComponentCache();
        const bool loaded = load(state, !active);
        QGuiApplication::setQuitOnLastWindowClosed(quitOnLast);
        if (loaded)
            say(QStringLiteral("%1: reloaded in %2 ms").arg(names.join(QStringLiteral(", "))).arg(took.elapsed()));
        else
            QGuiApplication::quit(); // compiled a moment ago, failed now: nothing left to show
    }

    bool load(const QVariant &state, bool quietly)
    {
        QQmlComponent component(engine, mainUrl());
        if (component.isError()) {
            sayErrors(component.errors());
            return false;
        }
        QVariantMap initial;
        if (geometry.isValid()) {
            initial[QStringLiteral("x")] = geometry.x();
            initial[QStringLiteral("y")] = geometry.y();
            initial[QStringLiteral("width")] = geometry.width();
            initial[QStringLiteral("height")] = geometry.height();
        }
        // Shown without taking the focus from wherever it is (the editor), for a moment.
        if (quietly)
            initial[QStringLiteral("flags")] = int(Qt::Window | Qt::WindowDoesNotAcceptFocus);
        QObject *root = component.createWithInitialProperties(initial, engine->rootContext());
        window = qobject_cast<QQuickWindow *>(root);
        if (!window) {
            sayErrors(component.errors());
            delete root;
            return false;
        }
        QQmlEngine::setObjectOwnership(window, QQmlEngine::CppOwnership);
        if (states & Qt::WindowMaximized)
            window->setWindowStates(states);
        if (quietly) {
            QPointer<QQuickWindow> shown = window;
            QTimer::singleShot(500, window, [shown] {
                if (shown)
                    shown->setFlag(Qt::WindowDoesNotAcceptFocus, false);
            });
        }
        if (state.isValid())
            QMetaObject::invokeMethod(window, "liveRestore", Q_ARG(QVariant, state));
        return true;
    }

    QQmlEngine *engine;
    QString source;
    QString mirror;
    QHash<QString, Watched> watched; // by source path
    QSet<QString> pending;
    QTimer poll;
    QTimer settle;
    QPointer<QQuickWindow> window;
    QRect geometry;
    Qt::WindowStates states;
};

} // namespace

// Starts the live mode on `engine` (the app's QQmlApplicationEngine): lays out the mirror in
// `mirror` from the exe and the client folder `source` (both UTF-8), loads Main.qml from it
// and watches the sources. False (and a message) when any of it fails: then there is no
// window, and the caller ends the app. Lives as long as the app.
extern "C" bool asobia_live_start(void *engine, const char *source, const char *mirror)
{
    if (!engine || !source || !mirror)
        return false;
    auto *live = new LiveReload(static_cast<QQmlApplicationEngine *>(engine), QString::fromUtf8(source),
                                QString::fromUtf8(mirror));
    if (!live->start()) {
        delete live;
        return false;
    }
    return true; // kept to the end of the process, like the engine
}
