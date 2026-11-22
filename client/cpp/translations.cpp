// Loads the window's translation. The .qm files are compiled from i18n/*.ts by build.rs and
// embedded as resources under :/i18n. Strings in QML are id-based (qsTrId), so even English
// comes from a .qm file; without one, QML would show the bare ids.
#include <QtCore/QCoreApplication>
#include <QtCore/QLocale>
#include <QtCore/QPointer>
#include <QtCore/QString>
#include <QtCore/QTranslator>
#include <QtGui/QGuiApplication>
#include <QtGui/QWindow>
#include <QtQml/QQmlEngine>
#include <QtQml/qqml.h>

namespace {

// The translator in use, so a new language can take its place.
QPointer<QTranslator> current;

// `lang` is a locale name such as "ru" or "en_GB"; empty means the system language.
bool install(const char *lang)
{
    QLocale locale = QLocale::system();
    if (lang && *lang)
        locale = QLocale(QString::fromUtf8(lang));
    // Dates and numbers in QML (Qt.locale()) follow the same language.
    QLocale::setDefault(locale);
    auto *translator = new QTranslator(QCoreApplication::instance());
    const QString dir = QStringLiteral(":/i18n");
    const QString name = QStringLiteral("asobia");
    const QString sep = QStringLiteral("_");
    if (!translator->load(locale, name, sep, dir)
        && !translator->load(QLocale(QLocale::English), name, sep, dir)) {
        delete translator;
        return false;
    }
    if (current) {
        QCoreApplication::removeTranslator(current);
        delete current;
    }
    QCoreApplication::installTranslator(translator);
    current = translator;
    return true;
}

} // namespace

// At start, before QML loads. Languages without a translation fall back to English. Returns
// false only when not even English could be loaded (a build problem).
extern "C" bool asobia_install_translator(const char *lang)
{
    return install(lang);
}

// While the window runs (the settings page): the new translation replaces the old one, and
// every QML engine of the window evaluates its translated bindings again
// (QQmlEngine::retranslate), so the window changes language without a restart.
extern "C" bool asobia_switch_translator(const char *lang)
{
    if (!install(lang))
        return false;
    for (QWindow *window : QGuiApplication::topLevelWindows()) {
        if (QQmlEngine *engine = qmlEngine(window))
            engine->retranslate();
    }
    return true;
}
