// RenderBench: renders a QML component offscreen with the GPU, frame by frame, for the smoke
// test's probes and benches only (ASOBIA_SMOKE=1). No window is created on any screen.
//
// QML element of Asobia.App. It builds a QQuickWindow driven by a QQuickRenderControl over the
// graphics API Qt Quick would use for a real window (Direct3D 11 on Windows), with one QRhi
// for the whole run, so what it measures is steady-state drawing (a grab of a hidden window,
// Backend.smokeGrab, creates a new device every time). Each frame it sets the root item's
// `phase` property to the frame number (the scene animates from it), then polishes, syncs and
// renders, and takes the CPU time of those steps and the GPU time the device reports
// (timestamp queries). It also counts how often the scene asked to be rendered again: a
// scene that only shows a 30 fps video should ask about 30 times a second.
#pragma once

#include <QtCore/QElapsedTimer>
#include <QtCore/QObject>
#include <QtCore/QPointer>
#include <QtCore/QTimer>
#include <QtCore/QUrl>
#include <QtCore/QVariantMap>
#include <QtGui/QColor>
#include <QtGui/QImage>
#include <QtQml/qqmlregistration.h>
#include <QtQuick/QQuickItem>

class QQuickRenderControl;
class QQuickWindow;
class QRhiTexture;
class QRhiRenderBuffer;
class QRhiTextureRenderTarget;
class QRhiRenderPassDescriptor;

class RenderBench : public QObject
{
    Q_OBJECT
    QML_ELEMENT

    Q_PROPERTY(bool running READ running NOTIFY runningChanged)
    // The root item of the component being rendered (null before start and after stop).
    Q_PROPERTY(QQuickItem *root READ root NOTIFY rootChanged)

public:
    explicit RenderBench(QObject *parent = nullptr);
    ~RenderBench() override;

    bool running() const { return m_timer.isActive(); }
    QQuickItem *root() const { return m_root; }

    // Creates `component` (a QML file URL of this engine) with `properties`, sized `width` x
    // `height` logical pixels at device pixel ratio `dpr`, and renders it `frames` times, one
    // frame every `intervalMs`. Emits `frameRendered` after each frame and `finished` with the
    // timings after the last. False when nothing could be set up (the reason is logged).
    Q_INVOKABLE bool start(const QUrl &component, const QVariantMap &properties, int width, int height,
                           double dpr, int frames, int intervalMs);
    // Renders one more frame and keeps it for `save` and `countNear` (the last frame of a run
    // is kept too). Only between `start` and `stop`.
    Q_INVOKABLE bool capture();
    // Saves the kept frame as PNG (device pixels).
    Q_INVOKABLE bool save(const QString &path) const;
    // How many pixels of the kept frame are within `tolerance` (per channel) of `color` (or,
    // with a negative tolerance, show any magenta tint: the probe clip's colour) and
    // lie outside the rounded rectangle `x`, `y`, `w`, `h` with corner `radius` (logical
    // pixels, scene coordinates) by more than one device pixel and less than 8 logical pixels
    // (the band around it: other shapes may have the same colour). With `inside` = true:
    // inside the rectangle, shrunk by one device pixel, instead.
    Q_INVOKABLE int countNear(double x, double y, double w, double h, double radius, const QColor &color,
                              int tolerance, bool inside) const;
    // Destroys the scene and the device.
    Q_INVOKABLE void stop();

Q_SIGNALS:
    void runningChanged();
    void rootChanged();
    void frameRendered(int index);
    // cpuMs and gpuMs: mean, p95 and max per frame; requests: renders the scene asked for per
    // second; seconds: the run's length.
    void finished(const QVariantMap &stats);

private:
    void tick();
    bool renderFrame(double *cpuMs, QImage *readBack = nullptr);
    void teardown();

    QQuickRenderControl *m_control = nullptr;
    QQuickWindow *m_window = nullptr;
    QPointer<QQuickItem> m_root;
    QRhiTexture *m_texture = nullptr;
    QRhiRenderBuffer *m_depth = nullptr;
    QRhiTextureRenderTarget *m_target = nullptr;
    QRhiRenderPassDescriptor *m_pass = nullptr;
    QTimer m_timer;
    QElapsedTimer m_clock;
    QImage m_kept;
    double m_dpr = 1;
    int m_frames = 0;
    int m_done = 0;
    int m_waited = 0;
    int m_requests = 0;
    QList<double> m_cpu;
    QList<double> m_gpu;
};
