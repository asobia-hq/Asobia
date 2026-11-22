// A cover picture decoded small, for the colour of its game's scheme (src/cover_seed.rs).
// Called on the cover-seed thread, never on the GUI thread: QImageReader and QImage are
// reentrant, and nothing here touches a window or the application object.
#include <QtCore/QBuffer>
#include <QtCore/QByteArray>
#include <QtGui/QImage>
#include <QtGui/QImageReader>

#include <cstddef>
#include <cstdint>
#include <cstring>

namespace {
// What cover_seed.rs reads back (keep both in sync).
constexpr int CoverOk = 0;
constexpr int CoverUnknownFormat = 1;
constexpr int CoverTooManyPixels = 2;
constexpr int CoverBroken = 3;

// The picture formats a store keeps covers in. Anything else (SVG, which is a document with
// its own references, and the rarer plugins) gives no colour.
bool allowedFormat(const QByteArray &format)
{
    static const char *const allowed[] = {"png", "jpeg", "jpg", "webp", "bmp", "gif"};
    for (const char *name : allowed) {
        if (format == name)
            return true;
    }
    return false;
}
} // namespace

// Decodes the picture in `data` (`len` bytes, already read by Rust) at most `max_side` pixels
// wide and high, aspect kept, into `out` as 0xAARRGGBB, row by row, and puts its size into
// `width` and `height`. The format comes from the content, never from a name. Its size comes
// from its header first: more than `max_pixels` pixels is refused before anything is decoded,
// and so is a picture that does not say its size. `capacity` is the room in `out` in pixels.
extern "C" int asobia_cover_pixels(const unsigned char *data, std::size_t len, int max_side,
                                   long long max_pixels, std::uint32_t *out,
                                   std::size_t capacity, int *width, int *height)
{
    *width = 0;
    *height = 0;
    if (!data || len == 0 || len > std::size_t(INT32_MAX) || max_side < 1)
        return CoverBroken;
    // No copy: the bytes stay Rust's and outlive this call.
    const QByteArray bytes = QByteArray::fromRawData(reinterpret_cast<const char *>(data),
                                                     qsizetype(len));
    QBuffer buffer;
    buffer.setData(bytes);
    if (!buffer.open(QIODevice::ReadOnly))
        return CoverBroken;
    QImageReader reader(&buffer);
    reader.setDecideFormatFromContent(true);
    reader.setAutoTransform(false);
    if (!allowedFormat(reader.format().toLower()))
        return CoverUnknownFormat;
    const QSize size = reader.size();
    if (!size.isValid() || size.isEmpty())
        return CoverBroken;
    if (qint64(size.width()) * qint64(size.height()) > max_pixels)
        return CoverTooManyPixels;
    QSize scaled = size;
    if (size.width() > max_side || size.height() > max_side)
        scaled = size.scaled(max_side, max_side, Qt::KeepAspectRatio).expandedTo(QSize(1, 1));
    // JPEG decodes straight at a fraction of its size; the other formats decode and shrink.
    reader.setScaledSize(scaled);
    QImage image = reader.read();
    if (image.isNull())
        return CoverBroken;
    image = image.convertToFormat(QImage::Format_ARGB32);
    const int w = image.width();
    const int h = image.height();
    if (w < 1 || h < 1 || std::size_t(w) * std::size_t(h) > capacity)
        return CoverBroken;
    for (int y = 0; y < h; ++y)
        std::memcpy(out + std::size_t(y) * std::size_t(w), image.constScanLine(y),
                    std::size_t(w) * sizeof(std::uint32_t));
    *width = w;
    *height = h;
    return CoverOk;
}
