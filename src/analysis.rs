use super::*;

impl Imaging {
    pub(super) fn invalidate_segment_mesh(&mut self, index: usize) {
        if self
            .mesh
            .as_ref()
            .is_some_and(|m| m.key.uses_segment(index))
        {
            self.mesh = None;
        }
    }

    // Encode only the affected scanlines, in Z/Y/X order. Replaying the same
    // brush with its returned bytes swaps those voxels back for undo or redo.
    pub(super) fn segment_brush(&mut self, c: &Command, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let s = &self.series[c.series];
        let center = c.voxel.ok_or("point")?;
        if !s.stack
            || center.iter().zip(s.dims).any(|(&p, n)| p >= n)
            || !(0.0..=250.).contains(&c.radius_mm)
        {
            return Err("geometry".into());
        }
        let radius = c.radius_mm as f64;
        let (spacing, dims) = (s.spacing, s.dims);
        let extent = |k: usize, r: f64| {
            let half = (r / spacing[k] as f64).floor() as usize;
            center[k].saturating_sub(half)..(center[k] + half + 1).min(dims[k])
        };
        let delta2 =
            |k: usize, p: usize| (center[k].abs_diff(p) as f64 * spacing[k] as f64).powi(2);
        let rows = || {
            extent(2, radius).flat_map(|z| {
                let r2 = (radius * radius - delta2(2, z)).max(0.);
                extent(1, r2.sqrt()).map(move |y| {
                    let x = extent(0, (r2 - delta2(1, y)).max(0.).sqrt());
                    let offset = y * dims[0];
                    (z, offset + x.start..offset + x.end)
                })
            })
        };
        let mut count = 0;
        for (_, row) in rows() {
            count += row.len();
            if count > 4 << 20 {
                return Err("mask_limit".into());
            }
        }
        if !bytes.is_empty() && (bytes.len() != count || bytes.iter().any(|&x| x > 1)) {
            return Err("mask".into());
        }
        let value = u8::from(!c.erase);
        let mut previous = Vec::with_capacity(count);
        if let Some(mask) = self.derived.get(&c.series) {
            for (z, row) in rows() {
                previous.extend(mask.slices[z].pixels[row].iter().map(|&x| x as u8));
            }
        } else {
            previous.resize(count, 0);
        }
        if bytes.is_empty() && previous.iter().all(|&x| x == value) {
            return Ok(Vec::new());
        }
        // Finish validation before the first write, including lazy mask allocation.
        if !self.derived.contains_key(&c.series) {
            self.store_mask(c.series, None)?;
        }
        let mask = self.derived.get_mut(&c.series).ok_or("mask")?;
        let mut restore = bytes.iter();
        for (z, row) in rows() {
            for pixel in &mut mask.slices[z].pixels[row] {
                *pixel = restore.next().copied().unwrap_or(value) as f32;
            }
        }
        self.invalidate_segment_mesh(c.series);
        Ok(previous)
    }

    // Read or swap one displayed plane. Return the old pixels for a reversible edit.
    pub(super) fn segment_plane(&mut self, c: &Command, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let s = &self.series[c.series];
        let [u, v, a] = s.plane(&c.plane)?;
        if !s.stack || c.index >= s.dims[a] {
            return Err("geometry".into());
        }
        let width = s.dims[u];
        let len = width * s.dims[v];
        let write = c.op == "set_segment_plane";
        if write && (bytes.len() != len || bytes.iter().any(|&b| b > 1)) {
            return Err("mask".into());
        }
        if !self.derived.contains_key(&c.series) {
            if !write {
                return Ok(vec![0; len]);
            }
            self.store_mask(c.series, None)?;
        }
        let mask = self.derived.get_mut(&c.series).ok_or("mask")?;
        let mut previous = vec![0; len];
        for (i, old) in previous.iter_mut().enumerate() {
            let [x, y, z] = mask.coordinate(&c.plane, c.index, i % width, i / width);
            let pixel = &mut mask.slices[z].pixels[y * mask.dims[0] + x];
            *old = *pixel as u8;
            if write {
                *pixel = bytes[i] as f32;
            }
        }
        if write && previous != bytes {
            self.invalidate_segment_mesh(c.series);
        }
        Ok(previous)
    }

    pub(super) fn store_segment(&mut self, index: usize, bytes: &[u8]) -> Result<(), String> {
        self.store_mask(index, Some(bytes))
    }
    fn store_mask(&mut self, index: usize, bytes: Option<&[u8]>) -> Result<(), String> {
        let s = self.series.get(index).ok_or("series")?;
        let [w, h, d] = s.dims;
        if !s.stack || bytes.is_some_and(|b| b.len() != w * h * d || b.iter().any(|&v| v > 1)) {
            return Err("mask".into());
        }
        // Each derived volume uses float storage for the existing surface renderer.
        // Share the original 64 Mi voxel budget across series, excluding the slot being replaced.
        let retained: usize = self
            .derived
            .iter()
            .filter(|(id, _)| **id != index)
            .map(|(_, mask)| mask.dims.iter().product::<usize>())
            .sum();
        if w * h * d > (64 << 20) - retained {
            return Err("mask_limit".into());
        }
        let mask = s.mask_from(bytes);
        self.invalidate_segment_mesh(index);
        self.derived.insert(index, mask);
        Ok(())
    }
}

impl Series {
    fn mask_from(&self, bytes: Option<&[u8]>) -> Self {
        let stride = self.dims[0] * self.dims[1];
        Self {
            key: String::new(),
            study: study::Study::default(),
            kind: "SEG".into(),
            label: "Local mask".into(),
            tags: BTreeMap::new(),
            dims: self.dims,
            spacing: self.spacing,
            axes: self.axes,
            calibrated: true,
            stack: true,
            window: [1., 2.],
            inverse: false,
            multi: false,
            slices: self
                .slices
                .iter()
                .enumerate()
                .map(|(z, source)| Slice {
                    padding: None,
                    instance: source.instance,
                    sop: source.sop.clone(),
                    origin: source.origin,
                    rgb: None,
                    pixels: match bytes {
                        Some(b) => b[z * stride..(z + 1) * stride]
                            .iter()
                            .map(|&x| x as f32)
                            .collect(),
                        None => vec![0.; stride],
                    },
                })
                .collect(),
        }
    }
    pub(super) fn overlay(
        &self,
        mask: &Self,
        cmd: &Command,
        end: usize,
    ) -> Result<Vec<u8>, String> {
        let [u, _, _] = self.plane(&cmd.plane)?;
        let mut pixels = self.render(cmd, end)?;
        for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % self.dims[u], i / self.dims[u]);
            let z = if cmd.plane == "axial" {
                cmd.index
            } else {
                self.dims[2] - 1 - y
            };
            if (cmd.start..=end).contains(&z) && mask.slice_value(&cmd.plane, cmd.index, x, y) > 0.
            {
                p[0] = p[0] / 2 + 122;
                p[1] = p[1] / 2 + 54;
                p[2] = p[2] / 2 + 12;
            }
        }
        Ok(pixels)
    }
}
