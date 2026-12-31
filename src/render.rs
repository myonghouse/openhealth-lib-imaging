use super::*;

pub(super) fn gray(v: f32, c: &Command, inverse: bool) -> u8 {
    let level = if c.voi == Some(modality::Voi::LinearExact) {
        (((v - c.center) / c.width + 0.5) * 255.).round() as u8
    } else if c.voi == Some(modality::Voi::Sigmoid) {
        (255. / (1. + (-4. * (v - c.center) / c.width).exp())).round() as u8
    } else if c.width <= 1. {
        if v <= c.center - 0.5 {
            0
        } else {
            255
        }
    } else {
        (((v - c.center + 0.5) / (c.width - 1.) + 0.5) * 255.).round() as u8
    };
    if c.invert ^ inverse {
        255 - level
    } else {
        level
    }
}

impl Series {
    pub(super) fn slice_value(&self, plane: &str, index: usize, x: usize, y: usize) -> f32 {
        match plane {
            "coronal" => self.at(x, index, self.dims[2] - 1 - y),
            "sagittal" => self.at(index, x, self.dims[2] - 1 - y),
            _ => self.at(x, y, index),
        }
    }
    pub(super) fn render(&self, c: &Command, end: usize) -> Result<Vec<u8>, String> {
        if !c.valid_window() {
            return Err("window".into());
        }
        if c.plane == "volume" || c.plane == "mip" {
            if !self.stack {
                return Err("geometry".into());
            }
            if !(64..=1024).contains(&c.size) {
                return Err("size".into());
            }
            return Ok(self.project(c, end));
        }
        let [u, v, w] = self.plane(&c.plane)?;
        if c.index >= self.dims[w] {
            return Err("slice".into());
        }
        let mut bytes = Vec::with_capacity(self.dims[u] * self.dims[v] * 4);
        if c.plane == "axial" {
            if let Some(rgb) = &self.slices[c.index].rgb {
                bytes.resize(rgb.len() / 3 * 4, 255);
                if let Some([brightness, contrast, saturation]) = c.color_adjust {
                    if !(-128.0..=128.).contains(&brightness)
                        || !(0.0..=3.).contains(&contrast)
                        || !(0.0..=3.).contains(&saturation)
                    {
                        return Err("range".into());
                    }
                    for ((out, p), &y) in bytes
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(rgb.as_chunks::<3>().0)
                        .zip(&self.slices[c.index].pixels)
                    {
                        for i in 0..3 {
                            let value = (((p[i] as f32 - y) * saturation + y - 127.5) * contrast
                                + 127.5
                                + brightness)
                                .round() as u8;
                            out[i] = if c.invert { 255 - value } else { value };
                        }
                    }
                } else {
                    for (out, &[r, g, b]) in bytes
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(rgb.as_chunks::<3>().0)
                    {
                        *out = if c.invert {
                            [255 - r, 255 - g, 255 - b, 255]
                        } else {
                            [r, g, b, 255]
                        };
                    }
                }
                return Ok(bytes);
            }
        }
        if c.plane == "axial" && !c.mask {
            let pixels = &self.slices[c.index].pixels;
            bytes.resize(pixels.len() * 4, 255);
            for (rgba, &value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
                let g = self.shade(value, c);
                *rgba = [g, g, g, 255];
            }
            return Ok(bytes);
        }
        for y in 0..self.dims[v] {
            for x in 0..self.dims[u] {
                let value = self.slice_value(&c.plane, c.index, x, y);
                let g = self.shade(value, c);
                let z = if c.plane == "axial" {
                    c.index
                } else {
                    self.dims[2] - 1 - y
                };
                if c.mask
                    && (c.start..=end).contains(&z)
                    && (c.threshold..=c.upper).contains(&value)
                {
                    bytes.extend([g / 3, g / 2 + 120, g / 2 + 98, 255]);
                } else {
                    bytes.extend([g, g, g, 255]);
                }
            }
        }
        Ok(bytes)
    }

    // The source grid stays unchanged for editing, measurements and export.
    // Optionally express the same camera in DICOM patient coordinates (LPS).
    pub(super) fn view_basis(&self, c: &Command) -> [V3; 3] {
        let (sin, cos) = (c.yaw % 360.).to_radians().sin_cos();
        let (sp, cp) = (c.pitch % 360.).to_radians().sin_cos();
        let forward = [sin * cp, cos * cp, -sp];
        let right = [cos, -sin, 0.];
        let down = cross(forward, right);
        let basis = [forward, right, down];
        if !c.patient_orientation {
            return basis;
        }
        let unit = |v: V3| {
            let length = dot(v, v).sqrt();
            v.map(|x| x / length)
        };
        let x = unit(self.axes[0]);
        let z = unit(self.axes[2]);
        let y = cross(z, x);
        basis.map(|v| [dot(v, x), dot(v, y), dot(v, z)])
    }

    fn gradient(&self, p: [usize; 3], start: usize, end: usize) -> V3 {
        let mut n: V3 = std::array::from_fn(|axis| {
            let mut a = p;
            let mut b = p;
            let (low, high) = if axis == 2 {
                (start, end)
            } else {
                (0, self.dims[axis] - 1)
            };
            a[axis] = a[axis].saturating_sub(2).max(low);
            b[axis] = (b[axis] + 2).min(high);
            let distance = (b[axis] - a[axis]).max(1) as f32 * self.spacing[axis];
            (self.at(a[0], a[1], a[2]) - self.at(b[0], b[1], b[2])) / distance
        });
        let len = dot(n, n).sqrt().max(0.0001);
        for v in &mut n {
            *v /= len
        }
        n
    }

    fn mip_color(&self, peak: f32, c: &Command) -> [u8; 4] {
        let g = self.shade(peak, c);
        let [r, g, b] = if c.hot {
            fusion::hot(g as f32 / 255.)
        } else {
            [g; 3]
        };
        [r, g, b, 255]
    }

    // On principal views adjacent pixels frequently map to the same ray.
    // Visit each source voxel on that ray once, even for very thin slices.
    #[inline]
    fn mip_sample(c: &Command, value: f32) -> bool {
        (!c.mip_range || (c.threshold..=c.upper).contains(&value)) && (!c.segmented || value > 0.)
    }

    fn principal_mip(&self, c: &Command, end: usize, scale: f32, right: V3, down: V3) -> Vec<u8> {
        let axis = |d: V3| d.iter().position(|v| v.abs() > 0.5).unwrap();
        let (u, v) = (axis(right), axis(down));
        let a = 3 - u - v;
        let low = [0, 0, c.start];
        let high = [self.dims[0], self.dims[1], end + 1];
        let coordinate = |i: usize, k: usize, sign: f32| {
            let offset = (i as f32 + 0.5 - c.size as f32 * 0.5) * scale;
            let p = (low[k] + high[k]) as f32 * 0.5 + sign.signum() * offset / self.spacing[k];
            (p >= low[k] as f32 && p < high[k] as f32).then_some(p as usize)
        };
        if let Some([x, y]) = c.pick {
            let (Some(col), Some(row)) = (coordinate(x, u, right[u]), coordinate(y, v, down[v]))
            else {
                return b"null".to_vec();
            };
            let mut p = [0; 3];
            p[u] = col;
            p[v] = row;
            let mut peak = f32::NEG_INFINITY;
            let mut hit = None;
            let positive = cross(right, down)[a] > 0.;
            for k in low[a]..high[a] {
                p[a] = if positive {
                    k
                } else {
                    high[a] - 1 - (k - low[a])
                };
                let value = self.at(p[0], p[1], p[2]);
                if value > peak && Self::mip_sample(c, value) {
                    peak = value;
                    hit = Some(p);
                }
            }
            return json!(hit).to_string().into_bytes();
        }
        let columns: Vec<_> = (0..c.size).map(|i| coordinate(i, u, right[u])).collect();
        let mut out = vec![0; c.size * c.size * 4];
        let mut last_row = None;
        let mut p = [0; 3];
        let stride = c.size * 4;
        for y in 0..c.size {
            let Some(row) = coordinate(y, v, down[v]) else {
                continue;
            };
            let base = y * stride;
            if last_row == Some(row) {
                out.copy_within(base - stride..base, base);
                continue;
            }
            last_row = Some(row);
            p[v] = row;
            let mut last_col = None;
            let mut color = [0; 4];
            for (x, &column) in columns.iter().enumerate() {
                let Some(col) = column else { continue };
                if last_col != Some(col) {
                    p[u] = col;
                    let mut peak = f32::NEG_INFINITY;
                    for k in low[a]..high[a] {
                        p[a] = k;
                        let value = self.at(p[0], p[1], p[2]);
                        if Self::mip_sample(c, value) {
                            peak = peak.max(value);
                        }
                    }
                    color = if peak.is_finite() {
                        self.mip_color(peak, c)
                    } else {
                        [0; 4]
                    };
                    last_col = Some(col);
                }
                let i = base + x * 4;
                out[i..i + 4].copy_from_slice(&color);
            }
        }
        out
    }

    // Orthographic rays in physical space. Clip to the selected slab before sampling.
    fn project(&self, c: &Command, end: usize) -> Vec<u8> {
        let [dx, dy, dz]: V3 = std::array::from_fn(|k| self.dims[k] as f32 * self.spacing[k]);
        let span = (dx * dx + dy * dy + dz * dz).sqrt();
        let scale = span * 0.79 / c.size as f32;
        let [forward, right, down] = self.view_basis(c);
        let aligned = |d: V3| d.iter().filter(|x| x.abs() > 1e-6).count() == 1;
        if c.plane == "mip" && aligned(right) && aligned(down) {
            return self.principal_mip(c, end, scale, right, down);
        }
        let base = c.pick.map_or(0, |[x, y]| y * c.size + x);
        let mut out = vec![
            0;
            if c.pick.is_some() {
                4
            } else {
                c.size * c.size * 4
            }
        ];
        let mut hit = None;
        let dir: V3 = std::array::from_fn(|k| forward[k] / self.spacing[k]);
        let low = [0., 0., c.start as f32];
        let high = [self.dims[0] as f32, self.dims[1] as f32, (end + 1) as f32];
        let step =
            (self.spacing[0].min(self.spacing[1]).min(self.spacing[2]) * 0.72).max(span / 1152.);
        let mip = c.plane == "mip";
        // Only monotone, saturating window functions permit early ray termination.
        let saturated = match c.voi {
            Some(modality::Voi::Linear | modality::Voi::LinearExact) => c.center + 0.5 * c.width,
            _ => f32::INFINITY,
        };
        let last = [self.dims[0] - 1, self.dims[1] - 1, end];
        for (idx, rgba) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let idx = base + idx;
            let u = ((idx % c.size) as f32 + 0.5 - c.size as f32 * 0.5) * scale;
            let v = ((idx / c.size) as f32 + 0.5 - c.size as f32 * 0.5) * scale;
            let origin: V3 = std::array::from_fn(|k| {
                (low[k] + high[k]) * 0.5 + (right[k] * u + down[k] * v) / self.spacing[k]
            });
            let (mut t, mut stop) = (-span, span);
            for k in 0..3 {
                if dir[k].abs() < 1e-8 {
                    if origin[k] < low[k] || origin[k] >= high[k] {
                        stop = t
                    }
                } else {
                    let a = (low[k] - origin[k]) / dir[k];
                    let b = (high[k] - origin[k]) / dir[k];
                    t = t.max(a.min(b));
                    stop = stop.min(a.max(b));
                }
            }
            let mut peak = f32::NEG_INFINITY;
            let mut alpha = 0.;
            let mut light = 0.;
            let mut inside = false;
            while t < stop {
                let p: [usize; 3] = std::array::from_fn(|k| {
                    ((origin[k] + dir[k] * t) as usize)
                        .clamp(if k == 2 { c.start } else { 0 }, last[k])
                });
                let value = self.at(p[0], p[1], p[2]);
                if mip && Self::mip_sample(c, value) {
                    if c.pick.is_some() && value > peak {
                        hit = Some(p);
                    }
                    peak = peak.max(value);
                    if c.pick.is_none() && peak >= saturated {
                        break;
                    }
                } else if !mip && value >= c.threshold && value <= c.upper {
                    if c.pick.is_some() {
                        return json!(p).to_string().into_bytes();
                    }
                    if !inside {
                        let normal = self.gradient(p, c.start, end);
                        let diffuse = (-dot(normal, forward) * 0.8
                            - dot(normal, down) * 0.45
                            - dot(normal, right) * 0.27)
                            .max(0.);
                        let shade = (0.28 + 0.72 * diffuse) * (0.84 - 0.46 * t / span);
                        let contribution = (1. - alpha) * c.opacity.clamp(0.05, 1.);
                        light += shade * contribution;
                        alpha += contribution;
                        if alpha >= 0.97 {
                            break;
                        }
                    }
                    inside = true;
                } else {
                    inside = false
                }
                let next = t + step;
                if next <= t {
                    break;
                }
                t = next;
            }
            if mip && peak.is_finite() {
                *rgba = self.mip_color(peak, c);
            } else if alpha > 0. {
                rgba.copy_from_slice(&[
                    (light * 255.) as u8,
                    (light * 232.) as u8,
                    (light * 201.) as u8,
                    255,
                ]);
            }
        }
        if c.pick.is_some() {
            return json!(hit).to_string().into_bytes();
        }
        out
    }
}
