#include "render_bench.h"

#include <QtCore/QDebug>
#include <QtCore/QtMath>
#include <QtQml/QQmlComponent>
#include <QtQml/QQmlEngine>
#include <QtQuick/QQuickGraphicsConfiguration>
#include <QtQuick/QQuickItem>
#include <QtQuick/QQuickRenderControl>
#include <QtQuick/QQuickRenderTarget>
#include <QtQuick/QQuickWindow>
// QRhi: Qt's graphics abstraction, public with limited compatibility promises since 6.6.
// Smoke test code only.
#include <rhi/qrhi.h>

#include <algorithm>

namespace {
bool smokeMode()
{
    return qEnvironmentVariable("ASOBIA_SMOKE") == QLatin1String("1");
}

QVariantMap summary(QList<double> values)
{
    QVariantMap out;
    if (values.isEmpty())
        return out;
    std::sort(values.begin(), values.end());
    double sum = 0;
    for (double v : values)
        sum += v;
    const qsizetype p95 = std::min(values.size() - 1, qsizetype(qCeil(values.size() * 0.95)) - 1);
    out[QStringLiteral("mean")] = sum / values.size();
    out[QStringLiteral("p95")] = values.at(std::max<qsizetype>(0, p95));
    out[QStringLiteral("max")] = values.last();
    out[QStringLiteral("count")] = values.size();
    return out;
}
} // namespace

RenderBench::RenderBench(QObject *parent)
    : QObject(parent)
{
    m_timer.setTimerType(Qt::PreciseTimer);
    connect(&m_timer, &QTimer::timeout, this, &RenderBench::tick);
}

RenderBench::~RenderBench()
{
    teardown();
}

bool RenderBench::start(const QUrl &component, const QVariantMap &properties, int width, int height, double dpr,
                        int frames, int intervalMs)
{
    if (!smokeMode() || m_window || width <= 0 || height <= 0 || frames <= 0)
        return false;
    QQmlEngine *engine = qmlEngine(this);
    if (!engine)
        return false;
    m_dpr = dpr > 0 ? dpr : 1;
    m_control = new QQuickRenderControl;
    m_window = new QQuickWindow(m_control);
    QQuickGraphicsConfiguration config;
    config.setTimestamps(true);
    m_window->setGraphicsConfiguration(config);
    m_window->resize(width, height);
    m_window->contentItem()->setSize(QSizeF(width, height));
    if (!m_control->initialize()) {
        qWarning("RenderBench: no graphics device");
        teardown();
        return false;
    }
    QRhi *rhi = m_control->rhi();
    const QSize pixels(qCeil(width * m_dpr), qCeil(height * m_dpr));
    m_texture = rhi->newTexture(QRhiTexture::RGBA8, pixels, 1,
                                QRhiTexture::RenderTarget | QRhiTexture::UsedAsTransferSource);
    m_depth = rhi->newRenderBuffer(QRhiRenderBuffer::DepthStencil, pixels, 1);
    if (!m_texture->create() || !m_depth->create()) {
        teardown();
        return false;
    }
    QRhiTextureRenderTargetDescription description{QRhiColorAttachment(m_texture)};
    description.setDepthStencilBuffer(m_depth);
    m_target = rhi->newTextureRenderTarget(description);
    m_pass = m_target->newCompatibleRenderPassDescriptor();
    m_target->setRenderPassDescriptor(m_pass);
    if (!m_target->create()) {
        teardown();
        return false;
    }
    QQuickRenderTarget target = QQuickRenderTarget::fromRhiRenderTarget(m_target);
    target.setDevicePixelRatio(m_dpr);
    m_window->setRenderTarget(target);

    QQmlComponent comp(engine, component);
    QObject *object = comp.isReady() ? comp.createWithInitialProperties(properties, qmlContext(this)) : nullptr;
    auto *item = qobject_cast<QQuickItem *>(object);
    if (!item) {
        qWarning() << "RenderBench: cannot create" << component << comp.errorString();
        delete object;
        teardown();
        return false;
    }
    item->setParentItem(m_window->contentItem());
    item->setSize(QSizeF(width, height));
    m_root = item;
    emit rootChanged();

    connect(m_control, &QQuickRenderControl::renderRequested, this, [this] { m_requests += 1; });
    connect(m_control, &QQuickRenderControl::sceneChanged, this, [this] { m_requests += 1; });
    m_frames = frames;
    m_done = 0;
    m_waited = 0;
    m_requests = 0;
    m_cpu.clear();
    m_gpu.clear();
    m_kept = QImage();
    m_clock.start();
    m_timer.start(std::max(1, intervalMs));
    emit runningChanged();
    return true;
}

bool RenderBench::renderFrame(double *cpuMs, QImage *readBack)
{
    if (!m_window)
        return false;
    QElapsedTimer t;
    t.start();
    m_control->polishItems();
    m_control->beginFrame();
    m_control->sync();
    m_control->render();
    QRhiReadbackResult result;
    if (readBack) {
        QRhiResourceUpdateBatch *batch = m_control->rhi()->nextResourceUpdateBatch();
        batch->readBackTexture(QRhiReadbackDescription(m_texture), &result);
        m_control->commandBuffer()->resourceUpdate(batch);
    }
    // An offscreen frame ends synchronously: readbacks are complete after this.
    m_control->endFrame();
    if (cpuMs)
        *cpuMs = t.nsecsElapsed() / 1e6;
    if (readBack) {
        const QImage image(reinterpret_cast<const uchar *>(result.data.constData()), result.pixelSize.width(),
                           result.pixelSize.height(), QImage::Format_RGBA8888_Premultiplied);
        *readBack = m_control->rhi()->isYUpInFramebuffer() ? image.flipped(Qt::Vertical) : image.copy();
    }
    return true;
}

void RenderBench::tick()
{
    if (!m_window || !m_root) {
        stop();
        return;
    }
    // A scene with a `ready` property is rendered without being measured until it is true
    // (videos decoding their first frames); at most 1500 ticks (or `frames`) are waited for it.
    const QVariant ready = m_root->property("ready");
    if (ready.isValid() && !ready.toBool()) {
        double ignored = 0;
        renderFrame(&ignored);
        if (++m_waited > std::max(m_frames, 1500)) {
            qWarning("RenderBench: the scene never got ready");
            m_timer.stop();
            emit runningChanged();
            emit finished(QVariantMap{{QStringLiteral("ready"), false}});
        }
        return;
    }
    if (m_done == 0) {
        m_requests = 0;
        m_clock.start();
    }
    m_root->setProperty("phase", m_done);
    double cpu = 0;
    renderFrame(&cpu);
    m_cpu.append(cpu);
    // The GPU time of the last frame the device has finished (a frame or two behind).
    const double gpu = m_control->commandBuffer() ? m_control->commandBuffer()->lastCompletedGpuTime() * 1e3 : 0;
    if (gpu > 0)
        m_gpu.append(gpu);
    emit frameRendered(m_done);
    m_done += 1;
    if (m_done < m_frames)
        return;
    m_timer.stop();
    const double seconds = m_clock.nsecsElapsed() / 1e9;
    capture();
    QVariantMap stats;
    stats[QStringLiteral("cpuMs")] = summary(m_cpu);
    stats[QStringLiteral("gpuMs")] = summary(m_gpu);
    stats[QStringLiteral("seconds")] = seconds;
    stats[QStringLiteral("requests")] = seconds > 0 ? m_requests / seconds : 0.0;
    stats[QStringLiteral("frames")] = m_done;
    stats[QStringLiteral("ready")] = true;
    QRhi *rhi = m_control->rhi();
    stats[QStringLiteral("device")] = QStringLiteral("%1, %2")
                                          .arg(QString::fromLatin1(rhi->backendName()),
                                               QString::fromUtf8(rhi->driverInfo().deviceName));
    emit runningChanged();
    emit finished(stats);
}

bool RenderBench::capture()
{
    if (!m_window)
        return false;
    double ignored = 0;
    m_kept = QImage();
    renderFrame(&ignored, &m_kept);
    return !m_kept.isNull();
}

bool RenderBench::save(const QString &path) const
{
    if (m_kept.isNull() || path.isEmpty())
        return false;
    QImage copy = m_kept;
    copy.setDevicePixelRatio(1);
    return copy.save(path, "PNG");
}

int RenderBench::countNear(double x, double y, double w, double h, double radius, const QColor &color, int tolerance,
                           bool inside) const
{
    if (m_kept.isNull())
        return -1;
    const QImage image = m_kept.convertToFormat(QImage::Format_RGB32);
    const double d = m_dpr;
    // The rounded rectangle in device pixels; a pixel counts by the distance of its centre.
    const double rx = x * d, ry = y * d, rw = w * d, rh = h * d;
    const double r = std::min({radius * d, rw / 2, rh / 2});
    const double margin = 1.0;
    // Only the band around this shape: the scene may hold other shapes of the same colour.
    const double reach = 8 * d;
    const auto signedDistance = [&](double px, double py) {
        // Distance to the rounded rectangle (negative inside).
        const double cx = rx + rw / 2, cy = ry + rh / 2;
        const double qx = std::abs(px - cx) - (rw / 2 - r);
        const double qy = std::abs(py - cy) - (rh / 2 - r);
        const double outside = std::hypot(std::max(qx, 0.0), std::max(qy, 0.0));
        return std::min(std::max(qx, qy), 0.0) + outside - r;
    };
    int count = 0;
    for (int py = 0; py < image.height(); ++py) {
        const auto *line = reinterpret_cast<const QRgb *>(image.constScanLine(py));
        for (int px = 0; px < image.width(); ++px) {
            const QRgb c = line[px];
            const bool near = tolerance < 0
                                  // Any visible magenta tint: red and blue well above green.
                                  ? qRed(c) - qGreen(c) > 24 && qBlue(c) - qGreen(c) > 24
                                  : std::abs(qRed(c) - color.red()) <= tolerance
                                        && std::abs(qGreen(c) - color.green()) <= tolerance
                                        && std::abs(qBlue(c) - color.blue()) <= tolerance;
            if (!near)
                continue;
            const double sd = signedDistance(px + 0.5, py + 0.5);
            if (inside ? sd < -margin : (sd > margin && sd <= reach))
                count += 1;
        }
    }
    return count;
}

void RenderBench::stop()
{
    const bool was = m_timer.isActive();
    m_timer.stop();
    teardown();
    if (was)
        emit runningChanged();
}

void RenderBench::teardown()
{
    if (m_root) {
        QQuickItem *root = m_root;
        m_root = nullptr;
        delete root;
        emit rootChanged();
    }
    delete m_window;
    m_window = nullptr;
    // The render target's resources belong to the control's device: release them first.
    delete m_target;
    m_target = nullptr;
    delete m_pass;
    m_pass = nullptr;
    delete m_depth;
    m_depth = nullptr;
    delete m_texture;
    m_texture = nullptr;
    delete m_control;
    m_control = nullptr;
}
