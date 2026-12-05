// Loads the window's translation. The .qm files are compiled from i18n/*.ts by build.rs and
// embedded as resources under :/i18n. Strings in QML are id-based (qsTrId), so even English
// comes from a .qm file; without one, QML would show the bare ids.
#include <QtCore/QByteArray>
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
// English, kept under it for ids the language lacks.
QPointer<QTranslator> fallback;

// Loads the translation of `locale` into `translator`: the file Qt's own lookup picks
// (asobia_de_AT, then asobia_de, ...), else the window's file for the same language when the
// region has none of its own: Portuguese outside Brazil reads Brazilian, Chinese in any
// region but a Traditional one reads Simplified (better than English for both). The files are
// named by the codes the language setting stores: zh_CN and pt_BR.
bool loadFor(QTranslator *translator, const QLocale &locale)
{
    const QString dir = QStringLiteral(":/i18n");
    const QString name = QStringLiteral("asobia");
    const QString sep = QStringLiteral("_");
    if (translator->load(locale, name, sep, dir))
        return true;
    switch (locale.language()) {
    case QLocale::Chinese:
        if (locale.script() != QLocale::TraditionalChineseScript)
            return translator->load(QStringLiteral("asobia_zh_CN"), dir);
        break;
    case QLocale::Portuguese:
        return translator->load(QStringLiteral("asobia_pt_BR"), dir);
    default:
        break;
    }
    return false;
}

// `lang` is a locale name such as "ru" or "zh_CN"; empty means the system language. "pseudo"
// is the accented, a third longer, bracketed test language of the smoke test's text audit
// (build.rs makes it from the English file): never offered in the window, English dates.
bool install(const char *lang)
{
    QLocale locale = QLocale::system();
    const bool pseudo = lang && QByteArray(lang) == "pseudo";
    if (pseudo)
        locale = QLocale(QLocale::English);
    else if (lang && *lang)
        locale = QLocale(QString::fromUtf8(lang));
    // Dates and numbers in QML (Qt.locale()) follow the same language.
    QLocale::setDefault(locale);
    // English is always installed, under the chosen language: an id the chosen language has
    // no words for yet (a string added since its file was last made, a draft that skipped
    // one) shows the English words, never the bare id.
    if (!fallback) {
        fallback = new QTranslator(QCoreApplication::instance());
        if (!loadFor(fallback, QLocale(QLocale::English))) {
            delete fallback;
            return false;
        }
        QCoreApplication::installTranslator(fallback);
    }
    auto *translator = new QTranslator(QCoreApplication::instance());
    const bool loaded = pseudo ? translator->load(QStringLiteral(":/i18n/asobia_pseudo.qm"))
                               : loadFor(translator, locale);
    if (current) {
        QCoreApplication::removeTranslator(current);
        delete current;
        current = nullptr;
    }
    if (loaded) {
        QCoreApplication::installTranslator(translator);
        current = translator;
    } else {
        // No file for this language: English only.
        delete translator;
    }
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
