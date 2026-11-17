// Loads the window's translation. The .qm files are compiled from i18n/*.ts by build.rs and
// embedded as resources under :/i18n. Strings in QML are id-based (qsTrId), so even English
// comes from a .qm file; without one, QML would show the bare ids.
#include <QtCore/QCoreApplication>
#include <QtCore/QLocale>
#include <QtCore/QString>
#include <QtCore/QTranslator>

// `lang` is a locale name such as "ru" or "en_GB"; empty means the system language.
// Languages without a translation fall back to English. Returns false only when not even
// English could be loaded (a build problem).
extern "C" bool asobia_install_translator(const char *lang)
{
    QLocale locale;
    if (lang && *lang) {
        locale = QLocale(QString::fromUtf8(lang));
        // Dates and numbers in QML (Qt.locale()) follow the same language.
        QLocale::setDefault(locale);
    }
    auto *translator = new QTranslator(QCoreApplication::instance());
    const QString dir = QStringLiteral(":/i18n");
    const QString name = QStringLiteral("asobia");
    const QString sep = QStringLiteral("_");
    if (translator->load(locale, name, sep, dir)
        || translator->load(QLocale(QLocale::English), name, sep, dir)) {
        QCoreApplication::installTranslator(translator);
        return true;
    }
    delete translator;
    return false;
}
