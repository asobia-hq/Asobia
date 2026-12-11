// The drawn cards of games without a cover (src/card_art/): an image provider for
// image://asobia-card/<key>, and the painting calls the Rust side draws a card with. All of it
// runs on Qt Quick's picture loading thread: QImage, QPainter and font outlines may be used
// off the GUI thread, and nothing here touches a window.
#include <QtCore/QBuffer>
#include <QtCore/QByteArray>
#include <QtCore/QStringList>
#include <QtCore/QTextBoundaryFinder>
#include <QtGui/QFont>
#include <QtGui/QFontMetricsF>
#include <QtGui/QImage>
#include <QtGui/QImageReader>
#include <QtGui/QLinearGradient>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtQml/QQmlApplicationEngine>
#include <QtQuick/QQuickImageProvider>

#include <cstddef>
#include <cstdint>

extern "C" bool asobia_card_draw(const char *key, std::size_t len, void *painter, double scale);

namespace {

// A card is drawn in units: 100 wide, 150 high.
constexpr double CardWidth = 100;
// Widths a card may be asked for. The window asks for at most its widest card, on a screen of
// high density.
constexpr int SmallestWidth = 16;
constexpr int LargestWidth = 1024;
constexpr int UsualWidth = 220;

QColor colour(std::uint32_t ink)
{
    return QColor::fromRgb(QRgb(0xff000000u | ink));
}

// The path src/card_art/painter.rs (`flat`) writes: a kind, then its points.
QPainterPath pathOf(const double *d, std::size_t len)
{
    QPainterPath path;
    path.setFillRule(Qt::WindingFill);
    for (std::size_t i = 0; i < len;) {
        const int kind = int(d[i++]);
        const std::size_t need = kind == 2 ? 6 : kind == 3 ? 0 : 2;
        if (i + need > len)
            break;
        switch (kind) {
        case 0: path.moveTo(d[i], d[i + 1]); break;
        case 1: path.lineTo(d[i], d[i + 1]); break;
        case 2: path.cubicTo(d[i], d[i + 1], d[i + 2], d[i + 3], d[i + 4], d[i + 5]); break;
        default: path.closeSubpath(); break;
        }
        i += need;
    }
    return path;
}

class CardProvider final : public QQuickImageProvider
{
public:
    CardProvider()
        : QQuickImageProvider(QQmlImageProviderBase::Image,
                              QQmlImageProviderBase::ForceAsynchronousImageLoading)
    {
    }

    QImage requestImage(const QString &id, QSize *size, const QSize &requestedSize) override
    {
        const int asked = requestedSize.width() > 0 ? requestedSize.width() : UsualWidth;
        const int w = qBound(SmallestWidth, asked, LargestWidth);
        const int h = qRound(w * 1.5);
        if (size)
            *size = QSize(w, h);
        QImage image(w, h, QImage::Format_ARGB32_Premultiplied);
        if (image.isNull())
            return {};
        image.fill(Qt::transparent);
        QPainter painter(&image);
        painter.setRenderHints(QPainter::Antialiasing | QPainter::SmoothPixmapTransform);
        const double scale = w / CardWidth;
        painter.scale(scale, scale);
        const QByteArray key = id.toUtf8();
        const bool drawn = asobia_card_draw(key.constData(), std::size_t(key.size()), &painter, scale);
        painter.end();
        return drawn ? image : QImage();
    }
};

// Titles are set in the window's own font at its heaviest, a little wide. Measured and drawn
// as outlines at one size and scaled, so the size that fits does not depend on the card's.
constexpr int SetSize = 100;

QFont titleFont()
{
    QFont font(QStringLiteral("Roboto Flex"));
    font.setPixelSize(SetSize);
    font.setWeight(QFont::Black);
    font.setHintingPreference(QFont::PreferNoHinting);
    font.setVariableAxis(QFont::Tag("wght"), 900);
    font.setVariableAxis(QFont::Tag("wdth"), 118);
    font.setVariableAxis(QFont::Tag("opsz"), 48);
    return font;
}

// The text broken where its language allows, every line at most `width` wide at SetSize;
// empty when some part is wider than that.
QStringList brokenInto(const QStringList &parts, const QList<double> &widths,
                       const QFontMetricsF &metrics, double width)
{
    QStringList lines;
    QString line;
    for (qsizetype i = 0; i < parts.size(); ++i) {
        if (widths[i] > width)
            return {};
        const QString longer = line + parts[i];
        if (!line.isEmpty() && metrics.horizontalAdvance(longer.trimmed()) > width) {
            lines.append(line.trimmed());
            line = parts[i];
        } else {
            line = longer;
        }
    }
    if (!line.trimmed().isEmpty())
        lines.append(line.trimmed());
    return lines;
}

} // namespace

extern "C" void asobia_card_install(void *engine)
{
    static_cast<QQmlApplicationEngine *>(engine)->addImageProvider(QStringLiteral("asobia-card"),
                                                                   new CardProvider);
}

extern "C" void asobia_card_fill(void *p, const double *path, std::size_t len, std::uint32_t ink)
{
    static_cast<QPainter *>(p)->fillPath(pathOf(path, len), colour(ink));
}

// `ends`: x y of the first colour's end and of the last's; three `places` (0 to 1) and `inks`.
extern "C" void asobia_card_fill_fade(void *p, const double *path, std::size_t len,
                                      const double *ends, const double *places,
                                      const std::uint32_t *inks)
{
    QLinearGradient fade(ends[0], ends[1], ends[2], ends[3]);
    for (int i = 0; i < 3; ++i)
        fade.setColorAt(qBound(0.0, places[i], 1.0), colour(inks[i]));
    static_cast<QPainter *>(p)->fillPath(pathOf(path, len), fade);
}

extern "C" void asobia_card_stroke(void *p, const double *path, std::size_t len, std::uint32_t ink,
                                   double width, bool round)
{
    const QPen pen(colour(ink), width, Qt::SolidLine, round ? Qt::RoundCap : Qt::FlatCap,
                   round ? Qt::RoundJoin : Qt::MiterJoin);
    static_cast<QPainter *>(p)->strokePath(pathOf(path, len), pen);
}

extern "C" void asobia_card_clip(void *p, const double *path, std::size_t len)
{
    auto *painter = static_cast<QPainter *>(p);
    painter->save();
    painter->setClipPath(pathOf(path, len), Qt::IntersectClip);
}

extern "C" void asobia_card_unclip(void *p)
{
    static_cast<QPainter *>(p)->restore();
}

// The picture in `data`, whole, inside `place` (x y w h) with round corners. One of nearly the
// place's shape fills it; any other is fitted into its middle. A picture smaller than its place
// keeps its pixels sharp (old programs' icons). src/cover_seed.rs has decoded these bytes
// before (format, size): what cannot be read now leaves the place empty.
extern "C" void asobia_card_picture(void *p, const unsigned char *data, std::size_t len,
                                    long long max_pixels, const double *place, double radius)
{
    if (!data || len == 0 || len > std::size_t(INT32_MAX))
        return;
    auto *painter = static_cast<QPainter *>(p);
    const QByteArray bytes = QByteArray::fromRawData(reinterpret_cast<const char *>(data),
                                                     qsizetype(len));
    QBuffer buffer;
    buffer.setData(bytes);
    if (!buffer.open(QIODevice::ReadOnly))
        return;
    QImageReader reader(&buffer);
    reader.setDecideFormatFromContent(true);
    const QSize size = reader.size();
    if (size.isEmpty() || qint64(size.width()) * qint64(size.height()) > max_pixels)
        return;
    QRectF target(place[0], place[1], place[2], place[3]);
    const double shape = double(size.width()) / size.height();
    const double room = target.width() / target.height();
    if (qAbs(shape / room - 1) > 0.03) {
        const QPointF middle = target.center();
        target.setSize(QSizeF(size).scaled(target.size(), Qt::KeepAspectRatio));
        target.moveCenter(middle);
    }
    const double scale = painter->transform().m11();
    const QSize pixels = (target.size() * scale).toSize().expandedTo(QSize(1, 1));
    const bool larger = size.width() < pixels.width();
    if (!larger)
        reader.setScaledSize(pixels);
    QImage image = reader.read();
    if (image.isNull())
        return;
    if (larger)
        image = image.scaled(pixels, Qt::IgnoreAspectRatio,
                             size.width() <= 64 ? Qt::FastTransformation : Qt::SmoothTransformation);
    QPainterPath corners;
    corners.addRoundedRect(target, radius, radius);
    // Filled, not clipped: a filled edge is smooth.
    QBrush brush(image);
    QTransform onto;
    onto.translate(target.x(), target.y());
    onto.scale(target.width() / image.width(), target.height() / image.height());
    brush.setTransform(onto);
    painter->fillPath(corners, brush);
}

// The text in the largest letters (at most `largest` high) that fit `place` in at most `lines`
// lines. A name too long even in the smallest is cut short with an ellipsis.
extern "C" void asobia_card_text(void *p, const char *text, std::size_t len, const double *place,
                                 double largest, int lines, std::uint32_t ink, bool centred)
{
    constexpr double Smallest = 4.5;
    constexpr double Step = 0.25;
    constexpr double LineHeight = 1.03;
    auto *painter = static_cast<QPainter *>(p);
    // An ampersand takes the next word with it: it never ends a line.
    const QString name = QString::fromUtf8(text, qsizetype(len))
                             .simplified()
                             .replace(QLatin1String("& "), QStringLiteral("&\u00a0"));
    if (name.isEmpty())
        return;
    const QRectF room(place[0], place[1], place[2], place[3]);
    const QFont font = titleFont();
    const QFontMetricsF metrics(font);

    QStringList parts;
    QList<double> widths;
    QTextBoundaryFinder breaks(QTextBoundaryFinder::Line, name);
    for (qsizetype from = 0, to = breaks.toNextBoundary(); to != -1;
         from = to, to = breaks.toNextBoundary()) {
        parts.append(name.mid(from, to - from));
        widths.append(metrics.horizontalAdvance(parts.last().trimmed()));
    }

    QStringList broken;
    double size = largest;
    for (; size >= Smallest; size -= Step) {
        broken = brokenInto(parts, widths, metrics, room.width() * SetSize / size);
        if (!broken.isEmpty() && broken.size() <= lines
            && broken.size() * size * LineHeight <= room.height())
            break;
        broken.clear();
    }
    if (broken.isEmpty()) {
        size = Smallest;
        // As many lines as there is room for, the last one cut short.
        const int most = qBound(1, int(room.height() / (size * LineHeight)), lines);
        const double width = room.width() * SetSize / size;
        QString rest = name;
        while (!rest.isEmpty() && broken.size() < most) {
            if (broken.size() == most - 1) {
                broken.append(metrics.elidedText(rest, Qt::ElideRight, width));
                break;
            }
            qsizetype fits = rest.size();
            while (fits > 1 && metrics.horizontalAdvance(rest.left(fits)) > width)
                --fits;
            const qsizetype space = fits < rest.size() ? rest.lastIndexOf(u' ', fits) : -1;
            // Between words, or else between whole characters (an emoji is several units).
            qsizetype cut = space > 0 ? space : fits;
            QTextBoundaryFinder whole(QTextBoundaryFinder::Grapheme, rest);
            whole.setPosition(cut);
            if (!whole.isAtBoundary() && whole.toPreviousBoundary() > 0)
                cut = whole.position();
            broken.append(rest.left(cut).trimmed());
            rest = rest.mid(cut).trimmed();
        }
    }

    const double height = broken.size() * size * LineHeight;
    // The first line's foot. Capitals are about 0.72 of the size high.
    const double first = centred ? room.y() + (room.height() - height) / 2 + size * 0.86
                                 : room.y() + size * 0.74;
    const double k = size / SetSize;
    for (qsizetype i = 0; i < broken.size(); ++i) {
        QPainterPath letters;
        letters.setFillRule(Qt::WindingFill);
        letters.addText(0, 0, font, broken[i]);
        // The font's letters overlap themselves; whole, or holes show in them.
        letters.setFillRule(Qt::WindingFill);
        const double wide = metrics.horizontalAdvance(broken[i]) * k;
        const double x = centred ? room.x() + (room.width() - wide) / 2 : room.x();
        QTransform set;
        set.translate(x, first + double(i) * size * LineHeight);
        set.scale(k, k);
        painter->fillPath(set.map(letters), colour(ink));
    }
}
