// SPDX-License-Identifier: Apache-2.0
// Shape data ported from AndroidX Compose Material3 MaterialShapes.kt,
// Copyright 2024 The Android Open Source Project, licensed under the Apache License 2.0.
// Changes: sampled as polar radius tables for QML (see below). Unlike the rest of the client
// (MIT OR Apache-2.0), this file is under Apache-2.0 only.
pragma Singleton
import QtQuick

// The Material 3 Expressive shape library, sampled as polar radius tables so any two shapes
// can be morphed (and rotated) on a spring.
//
// Vertex data and roundings are taken from AndroidX Compose Material3 `MaterialShapes.kt`
// (Copyright 2024 The Android Open Source Project, Apache License 2.0). The rounding here is
// a plain circular arc per corner (Compose also applies "smoothing"), and the morph is a
// per-angle blend of the two outlines (Compose matches corner features); for these star-like
// shapes the result looks the same at UI sizes.
QtObject {
    id: lib

    readonly property int samples: 144
    property var _cache: ({})

    // ---- shape definitions --------------------------------------------------------------
    // Points: [x, y, cornerRadius] in the shape's own units.
    function _def(name) {
        switch (name) {
        case "circle": return { circle: true }
        case "square": return { verts: [[0, 0, 0.3], [1, 0, 0.3], [1, 1, 0.3], [0, 1, 0.3]], cx: 0.5, cy: 0.5 }
        case "cookie4": return _custom([[1.237, 1.236, 0.258], [0.500, 0.918, 0.233]], 4, false)
        case "cookie6": return _custom([[0.723, 0.884, 0.394], [0.500, 1.099, 0.398]], 6, false)
        case "cookie7": return _star(7, 0.75, 0.5, true)
        case "cookie9": return _star(9, 0.8, 0.5, true)
        case "cookie12": return _star(12, 0.8, 0.5, true)
        case "sunny": return _star(8, 0.8, 0.15, false)
        case "verySunny": return _custom([[0.500, 1.080, 0.085], [0.358, 0.843, 0.085]], 8, false)
        case "softBurst": return _custom([[0.193, 0.277, 0.053], [0.176, 0.055, 0.053]], 10, false)
        case "flower": return _custom([[0.370, 0.187, 0], [0.416, 0.049, 0.381], [0.479, 0.001, 0.095]], 8, true)
        case "pill": return _custom([[0.961, 0.039, 0.426], [1.001, 0.428, 0], [1.000, 0.609, 1.0]], 2, true)
        case "clover4": return _custom([[0.500, 0.074, 0], [0.725, -0.099, 0.476]], 4, true)
        case "clover8": return _custom([[0.500, 0.036, 0], [0.758, -0.101, 0.209]], 8, false)
        case "pentagon": return _custom([[0.500, -0.009, 0.172], [1.030, 0.365, 0.164], [0.828, 0.970, 0.169]], 1, true)
        case "gem": return _custom([[0.499, 1.023, 0.241], [-0.005, 0.792, 0.208], [0.073, 0.258, 0.228], [0.433, -0.000, 0.491]], 1, true)
        case "oval": return { oval: true }
        case "softBoom": return _custom([[0.733, 0.454, 0], [0.839, 0.437, 0.532], [0.949, 0.449, 0.439], [0.998, 0.478, 0.174]], 16, true)
        case "burst": return _custom([[0.500, -0.006, 0.006], [0.592, 0.158, 0.006]], 12, false)
        }
        return { circle: true }
    }

    function _star(n, inner, rounding, rotNeg90) {
        const verts = []
        for (let i = 0; i < n; i++) {
            const a0 = Math.PI / n * 2 * i, a1 = Math.PI / n * (2 * i + 1)
            verts.push([Math.cos(a0), Math.sin(a0), rounding])
            verts.push([Math.cos(a1) * inner, Math.sin(a1) * inner, rounding])
        }
        if (rotNeg90)
            for (const v of verts) { const x = v[0]; v[0] = v[1]; v[1] = -x }
        return { verts: verts, cx: 0, cy: 0 }
    }

    // Port of MaterialShapes.doRepeat + customPolygon (centre 0.5, 0.5).
    function _custom(pnr, reps, mirroring) {
        const cx = 0.5, cy = 0.5
        const out = []
        if (mirroring) {
            const ang = pnr.map(p => Math.atan2(p[1] - cy, p[0] - cx) * 180 / Math.PI)
            const dist = pnr.map(p => Math.hypot(p[0] - cx, p[1] - cy))
            const actual = reps * 2
            const section = 360 / actual
            for (let it = 0; it < actual; it++) {
                for (let index = 0; index < pnr.length; index++) {
                    const i = it % 2 === 0 ? index : pnr.length - 1 - index
                    if (i > 0 || it % 2 === 0) {
                        const a = (section * it + (it % 2 === 0 ? ang[i] : section - ang[i] + 2 * ang[0])) * Math.PI / 180
                        out.push([Math.cos(a) * dist[i] + cx, Math.sin(a) * dist[i] + cy, pnr[i][2]])
                    }
                }
            }
        } else {
            const np = pnr.length
            for (let it = 0; it < np * reps; it++) {
                const p = pnr[it % np]
                const a = Math.floor(it / np) * 360 / reps * Math.PI / 180
                const dx = p[0] - cx, dy = p[1] - cy
                out.push([dx * Math.cos(a) - dy * Math.sin(a) + cx, dx * Math.sin(a) + dy * Math.cos(a) + cy, p[2]])
            }
        }
        return { verts: out, cx: cx, cy: cy }
    }

    // ---- outline: rounded corners as circular arcs ------------------------------------
    function _outline(def) {
        if (def.circle) {
            const pts = []
            for (let i = 0; i < 96; i++) {
                const a = i / 96 * 2 * Math.PI
                pts.push([Math.cos(a), Math.sin(a)])
            }
            return pts
        }
        if (def.oval) {
            // circle scaled (1, 0.64), rotated -45 degrees
            const pts = []
            const r = -Math.PI / 4
            for (let i = 0; i < 128; i++) {
                const a = i / 128 * 2 * Math.PI
                const x = Math.cos(a), y = Math.sin(a) * 0.64
                pts.push([x * Math.cos(r) - y * Math.sin(r), x * Math.sin(r) + y * Math.cos(r)])
            }
            return pts
        }
        const v = def.verts
        const n = v.length
        const cut = [], half = [], unitA = [], unitB = []
        for (let i = 0; i < n; i++) {
            const p = v[i], a = v[(i + n - 1) % n], b = v[(i + 1) % n]
            let ax = a[0] - p[0], ay = a[1] - p[1], bx = b[0] - p[0], by = b[1] - p[1]
            const la = Math.hypot(ax, ay), lb = Math.hypot(bx, by)
            ax /= la; ay /= la; bx /= lb; by /= lb
            unitA.push([ax, ay]); unitB.push([bx, by])
            const phi = Math.acos(Math.max(-1, Math.min(1, ax * bx + ay * by)))
            half.push(phi / 2)
            cut.push(p[2] > 0 && phi < Math.PI - 1e-4 ? p[2] / Math.tan(phi / 2) : 0)
        }
        // Two corners sharing an edge cannot cut more than the edge: scale both down.
        const scale = new Array(n).fill(1)
        for (let i = 0; i < n; i++) {
            const j = (i + 1) % n
            const len = Math.hypot(v[j][0] - v[i][0], v[j][1] - v[i][1])
            const need = cut[i] + cut[j]
            if (need > len && need > 0) {
                const s = len / need
                scale[i] = Math.min(scale[i], s)
                scale[j] = Math.min(scale[j], s)
            }
        }
        const pts = []
        for (let i = 0; i < n; i++) {
            const p = v[i]
            const d = cut[i] * scale[i]
            if (d <= 1e-6) {
                pts.push([p[0], p[1]])
                continue
            }
            const r = d * Math.tan(half[i])
            const ua = unitA[i], ub = unitB[i]
            let bx = ua[0] + ub[0], by = ua[1] + ub[1]
            const bl = Math.hypot(bx, by)
            bx /= bl; by /= bl
            const cdist = r / Math.sin(half[i])
            const cx = p[0] + bx * cdist, cy = p[1] + by * cdist
            const t1x = p[0] + ua[0] * d, t1y = p[1] + ua[1] * d
            const t2x = p[0] + ub[0] * d, t2y = p[1] + ub[1] * d
            const a1 = Math.atan2(t1y - cy, t1x - cx)
            let sweep = Math.atan2(t2y - cy, t2x - cx) - a1
            while (sweep > Math.PI) sweep -= 2 * Math.PI
            while (sweep < -Math.PI) sweep += 2 * Math.PI
            const steps = Math.max(2, Math.ceil(Math.abs(sweep) / (Math.PI / 18)))
            for (let k = 0; k <= steps; k++) {
                const a = a1 + sweep * k / steps
                pts.push([cx + Math.cos(a) * r, cy + Math.sin(a) * r])
            }
        }
        return pts
    }

    // ---- polar table: radius at `samples` evenly spaced angles, outline fit to [-1, 1] ---
    function table(name) {
        if (_cache[name])
            return _cache[name]
        const pts = _outline(_def(name))
        let minX = 1e9, minY = 1e9, maxX = -1e9, maxY = -1e9
        for (const p of pts) {
            minX = Math.min(minX, p[0]); maxX = Math.max(maxX, p[0])
            minY = Math.min(minY, p[1]); maxY = Math.max(maxY, p[1])
        }
        const cx = (minX + maxX) / 2, cy = (minY + maxY) / 2
        const k = 2 / Math.max(maxX - minX, maxY - minY)
        const q = pts.map(p => [(p[0] - cx) * k, (p[1] - cy) * k])
        const radii = new Array(samples)
        for (let i = 0; i < samples; i++) {
            const a = i / samples * 2 * Math.PI
            const dx = Math.cos(a), dy = Math.sin(a)
            let best = 0
            for (let j = 0; j < q.length; j++) {
                const p = q[j], e = q[(j + 1) % q.length]
                const ex = e[0] - p[0], ey = e[1] - p[1]
                const den = dx * ey - dy * ex
                if (Math.abs(den) < 1e-12)
                    continue
                const r = (p[0] * ey - p[1] * ex) / den
                const s = (p[0] * dy - p[1] * dx) / den
                if (s >= -1e-9 && s <= 1 + 1e-9 && r > best)
                    best = r
            }
            radii[i] = best
        }
        _cache[name] = radii
        return radii
    }

    // Closed polyline of the blend `t` between shapes a and b, rotated, fit into w x h.
    function points(a, b, t, rotationDeg, w, h) {
        const ra = table(a), rb = t > 0 ? table(b) : ra
        const out = new Array(samples + 1)
        const rot = rotationDeg * Math.PI / 180
        const hw = w / 2, hh = h / 2
        for (let i = 0; i < samples; i++) {
            const r = ra[i] + (rb[i] - ra[i]) * t
            const ang = i / samples * 2 * Math.PI + rot
            out[i] = Qt.point(hw + Math.cos(ang) * r * hw, hh + Math.sin(ang) * r * hh)
        }
        out[samples] = out[0]
        return out
    }
}
