//! 《山海来信》三幅原创节点缩略图。画稿使用 512 × 288 的纸面坐标，直接在目标尺寸上着色。

type Point = (f32, f32);

#[derive(Copy, Clone, Default)]
struct Ink(f32, f32, f32);

fn ink(rgb: u32) -> Ink {
    Ink(
        (rgb >> 16) as f32,
        ((rgb >> 8) & 255) as f32,
        (rgb & 255) as f32,
    )
}

impl Ink {
    fn mix(self, other: Ink, opacity: f32) -> Ink {
        let t = opacity.clamp(0., 1.);
        Ink(
            self.0 + (other.0 - self.0) * t,
            self.1 + (other.1 - self.1) * t,
            self.2 + (other.2 - self.2) * t,
        )
    }
}

// 每一层独立取样，增加一只鸟不会改变远山的轮廓。
struct Dice(u32);

impl Dice {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16777216.
    }

    fn range(&mut self, start: f32, end: f32) -> f32 {
        start + (end - start) * self.next()
    }
}

fn noise(x: f32, seed: u32) -> f32 {
    let sample = |i: i32| {
        let mut n = (i as u32).wrapping_mul(0x9e3779b9) ^ seed;
        n = (n ^ (n >> 16)).wrapping_mul(0x7feb352d);
        (n ^ (n >> 15)) as f32 / 2147483648. - 1.
    };
    let j = x.floor() as i32;
    let t = x - j as f32;
    sample(j) * (1. - t) + sample(j + 1) * t
}

fn rough(x: f32, seed: u32) -> f32 {
    noise(x * 0.056, seed) * 0.62
        + noise(x * 0.14, seed + 5) * 0.29
        + noise(x * 0.36, seed + 11) * 0.16
        + noise(x * 0.87, seed + 13) * 0.09
}

struct Print {
    width: usize,
    sx: f32,
    sy: f32,
    pixels: Vec<Ink>,
}

impl Print {
    fn rows(&self, top: f32, bottom: f32) -> std::ops::Range<usize> {
        (top * self.sy).floor().max(0.) as usize
            ..((bottom * self.sy).ceil() as usize).min(self.pixels.len() / self.width)
    }

    fn span(&mut self, row: usize, left: f32, right: f32, color: Ink, alpha: f32) {
        let start = (left * self.sx).max(0.);
        let end = (right * self.sx).min(self.width as f32);
        for col in start as usize..end.ceil() as usize {
            let x = col as f32;
            let coverage = (x + 1.).min(end) - x.max(start);
            let px = &mut self.pixels[row * self.width + col];
            *px = px.mix(color, alpha * coverage);
        }
    }

    fn oval(&mut self, (x, y): Point, rx: f32, ry: f32, color: Ink, alpha: f32) {
        for row in self.rows(y - ry, y + ry) {
            let v = (row as f32 + 0.5) / self.sy - y;
            let half = rx * (1. - (v / ry).powi(2)).max(0.).sqrt();
            self.span(row, x - half, x + half, color, alpha);
        }
    }

    fn line(&mut self, (x, y): Point, to: Point, weight: f32, color: Ink, alpha: f32) {
        let (dx, dy) = (to.0 - x, to.1 - y);
        let norm = (dx * dx + dy * dy).max(0.0001);
        let feather = 0.5 / self.sy;
        let radius = weight * 0.5 + feather;
        let left = ((x.min(to.0) - radius) * self.sx) as usize;
        let right = (((x.max(to.0) + radius) * self.sx).ceil() as usize).min(self.width);
        for row in self.rows(y.min(to.1) - radius, y.max(to.1) + radius) {
            let v = (row as f32 + 0.5) / self.sy - y;
            for col in left..right {
                let u = (col as f32 + 0.5) / self.sx - x;
                let t = ((u * dx + v * dy) / norm).clamp(0., 1.);
                let d = ((u - dx * t).powi(2) + (v - dy * t).powi(2)).sqrt();
                let px = &mut self.pixels[row * self.width + col];
                *px = px.mix(color, alpha * ((radius - d) * self.sy).clamp(0., 1.));
            }
        }
    }

    fn polygon(&mut self, points: &[Point], color: Ink) {
        let top = points.iter().map(|p| p.1).fold(288., f32::min);
        let bottom = points.iter().map(|p| p.1).fold(0., f32::max);
        let mut crossings = Vec::with_capacity(points.len());
        for row in self.rows(top, bottom) {
            let y = (row as f32 + 0.5) / self.sy;
            crossings.clear();
            let mut a = points[points.len() - 1];
            for &b in points {
                if (a.1 <= y) != (b.1 <= y) {
                    crossings.push(a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1));
                }
                a = b;
            }
            crossings.sort_unstable_by(f32::total_cmp);
            for pair in crossings.as_chunks::<2>().0 {
                self.span(row, pair[0], pair[1], color, 1.);
            }
        }
    }

    fn sky(&mut self, stops: &[(f32, u32)], sun: Point, glow: Ink, strength: f32) {
        for (row, scan) in self.pixels.chunks_exact_mut(self.width).enumerate() {
            let y = (row as f32 + 0.5) / self.sy;
            let i = stops
                .partition_point(|s| s.0 <= y)
                .clamp(1, stops.len() - 1);
            let (a, b) = (stops[i - 1], stops[i]);
            let base = ink(a.1).mix(ink(b.1), (y - a.0) / (b.0 - a.0));
            for (col, px) in scan.iter_mut().enumerate() {
                let x = (col as f32 + 0.5) / self.sx;
                let d = (x - sun.0).powi(2) + (y - sun.1).powi(2);
                *px = base.mix(glow, strength / (1. + d / 5100.));
            }
        }
    }

    fn disc(&mut self, (x, y): Point, radius: f32, top: Ink, bottom: Ink) {
        for row in self.rows(y - radius, y + radius) {
            let t = ((row as f32 + 0.5) / self.sy - y) / radius;
            let half = radius * (1. - t * t).max(0.).sqrt();
            self.span(row, x - half, x + half, top.mix(bottom, 0.5 + t * 0.5), 1.);
        }
    }

    // 山脊在纸面横向采样。沿山势扭曲的明暗切面和向下渐浓的雾气把各层分开。
    fn ridge(&mut self, peaks: &[Point], floor: f32, colors: [u32; 3], scale: f32, seed: u32) {
        let [shadow, light, mist] = colors.map(ink);
        // 将山脊投影到斜向的岩层上，山顶的亮面会随山势向左下延伸。
        let projected = |p: Point| p.0 + p.1 * 0.28;
        let mut slopes = [0.; 640];
        let mut segment = 0;
        for (i, slope) in slopes.iter_mut().enumerate() {
            while segment + 2 < peaks.len() && projected(peaks[segment + 1]) < i as f32 {
                segment += 1;
            }
            let (a, b) = (peaks[segment], peaks[segment + 1]);
            *slope = (b.1 - a.1) / (b.0 - a.0);
        }
        let mut segment = 0;
        for col in 0..self.width {
            let x = (col as f32 + 0.5) / self.sx;
            while segment + 2 < peaks.len() && peaks[segment + 1].0 < x {
                segment += 1;
            }
            let (a, b) = (peaks[segment], peaks[segment + 1]);
            let slope = (b.1 - a.1) / (b.0 - a.0);
            let crest = a.1 + slope * (x - a.0) + rough(x, seed) * scale;
            let base = (floor - crest).max(1.);
            for row in self.rows(crest, floor) {
                let y = (row as f32 + 0.5) / self.sy;
                let depth = y - crest;
                let u = depth / base;
                let fold = projected((x, y)) + rough(y + x * 0.3, seed + 1) * 6.5;
                let face = slopes[(fold as usize).min(slopes.len() - 1)];
                let texture = rough(fold, seed + 17) + rough(fold - y * 0.33, seed + 19) * 0.52;
                let lit = (0.20 - 0.4 * face + texture * 0.9 - u * 0.22).clamp(0., 1.)
                    * (1. - u * 1.32).max(0.);
                let tone = shadow.mix(light, lit).mix(mist, u * u);
                let px = &mut self.pixels[row * self.width + col];
                *px = px.mix(tone, (depth * self.sy + 0.5).clamp(0., 1.));
            }
        }
    }

    fn cirrus(&mut self, (x, y): Point, size: f32, color: Ink, seed: u32) {
        let mut dice = Dice(seed);
        for _ in 0..24 {
            let t = dice.range(-1., 1.);
            let center = (
                x + t * size,
                y + (dice.range(-4., 5.) + t * 4.) * size / 74.,
            );
            self.oval(
                center,
                dice.range(0.13, 0.65) * size,
                dice.range(0.45, 2.5) * size / 74.,
                color,
                dice.range(0.12, 0.35),
            );
        }
    }

    fn birds(&mut self, flock: &[(f32, f32, f32)], color: Ink) {
        for &(x, y, s) in flock {
            let wings = [
                (-1., -0.26),
                (-0.54, -0.31),
                (-0.05, -0.09),
                (0.34, -0.50),
                (0.94, -0.61),
                (0.51, -0.39),
                (0.08, 0.04),
                (0., 0.24),
                (-0.37, -0.08),
            ];
            self.polygon(&wings.map(|(u, v)| (x + u * s, y + v * s)), color);
        }
    }

    fn water(&mut self, horizon: f32, center: f32, palette: [u32; 4], seed: u32) {
        let [far, near, gleam, reflection] = palette.map(ink);
        let mut dice = Dice(seed);
        for row in self.rows(horizon, 288.) {
            let y = (row as f32 + 0.5) / self.sy;
            let u = ((y - horizon) / (288. - horizon)).max(0.);
            let base = far.mix(near, u.powf(0.68));
            let shift = noise(y * 0.57, seed) * (8. + u * 25.);
            for col in 0..self.width {
                let x = (col as f32 + 0.5) / self.sx;
                let d = (x - center - shift) / (36. + u * 55.);
                self.pixels[row * self.width + col] =
                    base.mix(reflection, (0.75 - u * 0.4) / (1. + d * d));
            }
        }
        for _ in 0..600 {
            let u = dice.next();
            let x = dice.range(0., 512.);
            let y = horizon + (288. - horizon) * u;
            let c = if dice.next() < 0.47 { near } else { far };
            self.oval(
                (x, y),
                dice.range(1., 19.) * (0.5 + u),
                0.4 + u * 0.7,
                c,
                dice.range(0.1, 0.4),
            );
        }
        for _ in 0..195 {
            let u = dice.next().powi(2);
            let x = center + (dice.next() - dice.next()) * (44. + 31. * u);
            let y = horizon + (288. - horizon) * u;
            self.oval(
                (x, y),
                dice.range(1., 13.) * (0.7 + u),
                0.55 + u * 0.8,
                gleam,
                dice.range(0.25, 1.),
            );
        }
    }

    fn finish(self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.pixels.len() * 4);
        let mut dice = Dice(0x5ba91321);
        for px in self.pixels {
            let grain = (dice.next() + dice.next() - 1.) * 16. + 0.5;
            bytes.extend_from_slice(&[
                (px.0 + grain) as u8,
                (px.1 + grain) as u8,
                (px.2 + grain) as u8,
                255,
            ]);
        }
        bytes
    }
}

fn grove(p: &mut Print, a: Point, b: Point, height: f32, color: Ink, seed: u32) {
    let mut dice = Dice(seed);
    let mut x = a.0;
    while x < b.0 {
        let y = a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0);
        let taper = ((288. - y) * 0.035).clamp(0., 1.);
        let h = height * dice.range(0.24, 1.) * (1. + 0.45 * noise(x * 0.08, seed)) * taper;
        let w = h * dice.range(0.08, 0.19);
        for i in 0..3 {
            let offset = h * i as f32 * 0.22;
            let r = w * (0.52 + 0.24 * i as f32);
            p.polygon(
                &[
                    (x, y - h + offset),
                    (x + r, y - h * 0.40 + offset),
                    (x - r, y - h * 0.41 + offset),
                ],
                color,
            );
        }
        x += dice.range(1., 3.4);
    }
}

fn pine(p: &mut Print) {
    let bark = ink(0x082939);
    let tips = ink(0x23535a);
    p.polygon(
        &[
            (15., 249.),
            (40., 216.),
            (51., 186.),
            (48., 162.),
            (59., 144.),
            (60., 120.),
            (91., 88.),
            (66., 122.),
            (66., 145.),
            (57., 167.),
            (61., 189.),
            (51., 219.),
            (43., 250.),
        ],
        bark,
    );
    p.line((51., 216.), (59., 192.), 2., tips, 0.82);
    let mut dice = Dice(0x1234abcd);
    for (a, b, top, w, h) in [
        ((47., 207.), (16., 183.), (-10., 166.), 40., 13.),
        ((56., 186.), (87., 174.), (114., 148.), 38., 12.),
        ((53., 176.), (42., 147.), (18., 134.), 42., 15.),
        ((63., 150.), (104., 133.), (89., 119.), 29., 11.),
        ((66., 142.), (98., 134.), (134., 120.), 29., 9.),
        ((63., 126.), (48., 110.), (30., 106.), 35., 11.),
        ((74., 108.), (88., 100.), (95., 87.), 34., 12.),
    ] {
        p.line(a, b, 4.3, bark, 1.);
        p.line(b, top, 2.9, bark, 1.);
        for _ in 0..8 {
            let t = dice.range(-0.9, 0.9);
            let branch = (
                top.0 + t * w,
                top.1 + dice.range(-0.3, 0.5) * h + t * t * h * 0.4,
            );
            p.line(b, branch, 1.25, bark, 1.);
            for _ in 0..11 {
                let u = dice.range(-0.28, 0.28);
                let v = dice.range(-0.68, 0.28);
                let center = (branch.0 + u * w, branch.1 + v * h);
                let tone = bark.mix(tips, (-v * 0.66 + t * 0.17).max(0.));
                p.oval(center, dice.range(1.7, 6.), dice.range(1.4, 4.), tone, 1.);
            }
        }
    }
}

fn evening(p: &mut Print) {
    let sun = (319., 88.);
    p.sky(
        &[
            (0., 0x3592a1),
            (49., 0x95c7bf),
            (106., 0xffe2a1),
            (190., 0xf8aa66),
        ],
        sun,
        ink(0xffdf8f),
        0.82,
    );
    p.cirrus((45., 54.), 101., ink(0xffefc2), 175);
    p.cirrus((451., 74.), 83., ink(0xffe9a3), 184);
    p.disc(sun, 46., ink(0xff882e), ink(0xef3f22));
    p.cirrus((256., 102.), 51., ink(0xffd88f), 587);
    p.ridge(
        &[
            (0., 92.),
            (66., 110.),
            (119., 80.),
            (145., 86.),
            (185., 55.),
            (219., 91.),
            (239., 86.),
            (281., 116.),
            (332., 130.),
            (397., 90.),
            (426., 110.),
            (486., 69.),
            (512., 77.),
        ],
        177.,
        [0x5898a1, 0xd7d9bd, 0xfce4ad],
        10.,
        2803,
    );
    p.ridge(
        &[
            (0., 99.),
            (71., 86.),
            (145., 128.),
            (198., 99.),
            (222., 119.),
            (243., 113.),
            (304., 156.),
            (355., 127.),
            (375., 132.),
            (417., 106.),
            (446., 120.),
            (512., 84.),
        ],
        179.,
        [0x27798b, 0x65a5a9, 0xd0d7bb],
        9.,
        241,
    );
    p.cirrus((157., 147.), 81., ink(0xfedfa5), 217);
    p.cirrus((362., 156.), 66., ink(0xffe8b4), 567);
    p.ridge(
        &[
            (0., 102.),
            (31., 123.),
            (73., 113.),
            (160., 155.),
            (186., 151.),
            (276., 185.),
            (330., 181.),
            (381., 151.),
            (410., 146.),
            (467., 117.),
            (512., 112.),
        ],
        180.,
        [0x104866, 0x377a80, 0x7bb6b2],
        6.5,
        1364,
    );
    p.water(179., sun.0, [0xb1cfb8, 0x166479, 0xfff1ad, 0xffad4f], 193);
    let dark = ink(0x082939);
    grove(p, (414., 183.), (513., 143.), 18., ink(0x103c4a), 634);
    p.polygon(
        &[
            (356., 185.),
            (419., 179.),
            (489., 153.),
            (512., 140.),
            (512., 192.),
            (453., 191.),
            (429., 187.),
        ],
        ink(0x103c4a),
    );
    pine(p);
    p.polygon(
        &[
            (0., 218.),
            (25., 224.),
            (52., 227.),
            (68., 237.),
            (95., 239.),
            (121., 249.),
            (151., 251.),
            (185., 261.),
            (155., 266.),
            (67., 265.),
            (0., 275.),
        ],
        dark,
    );
    p.polygon(
        &[
            (0., 258.),
            (89., 263.),
            (157., 273.),
            (198., 288.),
            (0., 288.),
        ],
        dark,
    );
    grove(p, (0., 224.), (38., 230.), 25., dark, 635);
    grove(p, (411., 270.), (512., 232.), 33., dark, 487);
    p.polygon(
        &[
            (346., 288.),
            (412., 267.),
            (477., 245.),
            (512., 227.),
            (512., 288.),
        ],
        dark,
    );
    // 一叶帆船，船身下只留下几道碎影。
    p.line((227., 189.), (227., 218.), 1.4, dark, 1.);
    p.polygon(&[(226., 190.), (226., 213.), (210., 213.)], ink(0xffedb6));
    p.polygon(&[(229., 195.), (241., 213.), (229., 212.)], ink(0xe59859));
    p.polygon(
        &[
            (203., 214.),
            (225., 216.),
            (248., 214.),
            (240., 221.),
            (211., 221.),
        ],
        dark,
    );
    for (x, y, w) in [
        (226., 223., 15.),
        (230., 226., 7.),
        (222., 230., 12.),
        (227., 237., 4.),
    ] {
        p.oval((x, y), w, 0.9, dark, 0.46);
    }
    p.birds(
        &[
            (224., 54., 6.),
            (241., 45., 8.5),
            (263., 48., 5.),
            (255., 32., 4.),
        ],
        dark,
    );
}

fn starlight(p: &mut Print, moon: Point) {
    let mut dice = Dice(0xea4072);
    let silver = ink(0xfff8db);
    for _ in 0..430 {
        let (x, y) = (dice.range(0., 512.), dice.range(0., 152.));
        let r = 0.35 + dice.next().powi(6) * 1.1;
        p.oval((x, y), r, r, silver, dice.range(0.18, 0.9));
    }
    for _ in 0..34 {
        let radius = dice.range(56., 380.);
        let start = dice.range(-1.3, 0.42);
        let length = dice.range(0.15, 0.88);
        let at = |t: f32| (moon.0 + t.cos() * radius, 166. + t.sin() * radius);
        let steps = (radius * length / 5.).ceil() as usize;
        let mut previous = at(start);
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let next = at(start + length * t);
            p.line(previous, next, 0.8, ink(0xb3e7ff), 0.42 * t);
            previous = next;
        }
        p.oval(previous, 0.98, 0.98, silver, 0.8);
    }
    for (x, y, s) in [
        (52., 73., 3.),
        (199., 27., 2.4),
        (293., 56., 4.),
        (441., 42., 4.5),
        (237., 88., 2.8),
    ] {
        p.line((x - s, y), (x + s, y), 0.76, silver, 0.85);
        p.line((x, y - s * 1.5), (x, y + s * 1.5), 0.84, silver, 0.91);
        p.oval((x, y), 1.6, 1.6, silver, 1.);
    }
    for i in (1..=6).rev() {
        let r = 33. + i as f32 * 5.5;
        p.oval(moon, r, r, ink(0xb3eaff), 0.055);
    }
    p.disc(moon, 33., ink(0xfffce5), ink(0xc9edff));
    for _ in 0..55 {
        let a = dice.range(0., std::f32::consts::TAU);
        let r = dice.range(5., 28.);
        let pt = (moon.0 + r * a.cos(), moon.1 + r * a.sin());
        p.oval(
            pt,
            dice.range(1., 5.),
            dice.range(0.8, 4.),
            ink(0x8abbdd),
            dice.range(0.05, 0.19),
        );
    }
}

fn cloud_bank(p: &mut Print, (x, y): Point, span: f32, seed: u32) {
    let mut dice = Dice(seed);
    for i in 0..68 {
        let u = dice.range(-1., 1.);
        let scale = (1. - u * u) * dice.range(0.4, 1.);
        let dy = dice.range(-4., 4.) - scale * 7. + 3. * noise(u * 5., seed);
        let tone = ink(0x9ec4ef).mix(ink(0xffdfeb), (-dy - 2.) * 0.062);
        let point = (x + span * u, y + dy + i as f32 * 0.07);
        p.oval(point, 3. + 20. * scale, 1. + 6. * scale, tone, 0.41);
    }
    p.cirrus((x, y + 3.), span, ink(0xa0bde8), seed + 193);
}

fn night(p: &mut Print) {
    let moon = (147., 69.);
    p.sky(
        &[
            (0., 0x080e34),
            (48., 0x172864),
            (103., 0x365da4),
            (159., 0x8db5db),
            (204., 0xffb1a2),
        ],
        moon,
        ink(0x79cdff),
        0.58,
    );
    starlight(p, moon);
    p.cirrus((47., 122.), 85., ink(0x8fb6e6), 4001);
    p.cirrus((265., 119.), 64., ink(0xffc3ce), 5700);
    p.ridge(
        &[
            (0., 103.),
            (40., 124.),
            (83., 101.),
            (127., 143.),
            (165., 150.),
            (223., 124.),
            (251., 146.),
            (312., 108.),
            (335., 125.),
            (433., 96.),
            (465., 118.),
            (512., 98.),
        ],
        194.,
        [0x4469aa, 0xa2c7ec, 0xfac1cd],
        8.,
        9178,
    );
    p.ridge(
        &[
            (0., 120.),
            (89., 159.),
            (154., 166.),
            (203., 144.),
            (236., 153.),
            (278., 128.),
            (307., 116.),
            (333., 83.),
            (346., 92.),
            (363., 68.),
            (396., 113.),
            (412., 108.),
            (461., 157.),
            (512., 123.),
        ],
        228.,
        [0x1a3472, 0xb8edff, 0xa8caef],
        11.,
        14,
    );
    // 云海里有两层更近的山头。
    cloud_bank(p, (142., 168.), 126., 741);
    cloud_bank(p, (363., 177.), 98., 173);
    p.ridge(
        &[
            (0., 131.),
            (40., 140.),
            (118., 189.),
            (154., 175.),
            (217., 218.),
            (312., 176.),
            (345., 177.),
            (412., 142.),
            (445., 159.),
            (512., 115.),
        ],
        280.,
        [0x11245a, 0x3668a5, 0x778bc3],
        7.,
        214,
    );
    cloud_bank(p, (119., 203.), 86., 153);
    cloud_bank(p, (336., 211.), 117., 912);
    cloud_bank(p, (202., 222.), 91., 7625);
    cloud_bank(p, (256., 244.), 133., 953);
    p.ridge(
        &[
            (0., 151.),
            (32., 167.),
            (81., 181.),
            (118., 220.),
            (164., 234.),
            (213., 272.),
            (268., 254.),
            (327., 225.),
            (361., 233.),
            (445., 177.),
            (512., 148.),
        ],
        288.,
        [0x091634, 0x1d3776, 0x102455],
        7.,
        7234,
    );
    let dark = ink(0x060e24);
    grove(p, (0., 190.), (166., 287.), 49., dark, 5713);
    grove(p, (325., 283.), (512., 193.), 55., dark, 512);
    p.polygon(&[(0., 182.), (76., 228.), (175., 288.), (0., 288.)], dark);
    p.polygon(
        &[(302., 288.), (382., 253.), (512., 186.), (512., 288.)],
        dark,
    );
}

fn lighthouse(p: &mut Print) {
    let soot = ink(0x3b233c);
    let brick = ink(0xb6343c);
    let cream = ink(0xffefc1);
    p.polygon(
        &[(360., 189.), (367., 90.), (390., 90.), (399., 189.)],
        cream,
    );
    p.polygon(
        &[(378., 92.), (390., 91.), (399., 189.), (380., 189.)],
        ink(0xb77271),
    );
    p.polygon(
        &[(385., 92.), (390., 92.), (399., 189.), (389., 189.)],
        ink(0x754557),
    );
    for (top, bottom) in [(104., 121.), (146., 165.)] {
        let left = |y: f32| 367. - (y - 90.) * 0.071;
        let right = |y: f32| 390. + (y - 90.) * 0.091;
        p.polygon(
            &[
                (left(top), top),
                (right(top), top),
                (right(bottom), bottom),
                (left(bottom), bottom),
            ],
            brick,
        );
        p.polygon(
            &[
                (380., top),
                (right(top), top),
                (right(bottom), bottom),
                (380., bottom),
            ],
            ink(0x762e42),
        );
    }
    p.line((373., 130.), (373., 136.), 3.4, soot, 1.);
    p.line((371., 171.), (371., 184.), 6., soot, 1.);
    p.polygon(&[(357., 85.), (400., 85.), (391., 95.), (366., 95.)], soot);
    p.polygon(&[(367., 85.), (367., 65.), (390., 65.), (390., 85.)], soot);
    p.polygon(
        &[(370., 82.), (370., 68.), (386., 68.), (386., 82.)],
        ink(0xffb13d),
    );
    p.oval((375., 74.), 5., 6., cream, 1.);
    p.line((379., 68.), (379., 82.), 1.7, soot, 1.);
    p.polygon(&[(362., 66.), (378., 52.), (396., 66.)], soot);
    p.polygon(&[(361., 66.), (378., 52.), (374., 65.)], brick);
    p.line((378., 53.), (378., 44.), 1.7, soot, 1.);
    p.oval((378., 45.), 2., 2., soot, 1.);
    for x in [358., 362., 367., 390., 395., 399.] {
        p.line((x, 77.), (x, 86.), 1., soot, 1.);
    }
    p.line((357., 77.), (400., 77.), 1.3, soot, 1.);
    p.line((355., 85.), (402., 85.), 2.7, soot, 1.);
    p.polygon(
        &[
            (397., 184.),
            (397., 164.),
            (411., 153.),
            (449., 164.),
            (449., 185.),
        ],
        ink(0xf5c399),
    );
    p.polygon(
        &[(412., 161.), (449., 164.), (449., 185.), (412., 184.)],
        ink(0x92505c),
    );
    p.polygon(
        &[
            (393., 165.),
            (410., 150.),
            (437., 150.),
            (454., 165.),
            (421., 165.),
            (410., 155.),
            (400., 165.),
        ],
        soot,
    );
    p.line((405., 168.), (405., 176.), 4., soot, 1.);
    p.line((426., 170.), (426., 174.), 4., cream, 1.);
}

fn morning(p: &mut Print) {
    let sun = (160., 137.);
    p.sky(
        &[
            (0., 0xb75d80),
            (62., 0xf28b7e),
            (125., 0xffb271),
            (186., 0xffdd9e),
        ],
        sun,
        ink(0xffd779),
        0.87,
    );
    p.cirrus((79., 39.), 121., ink(0xffb497), 541);
    p.cirrus((454., 55.), 115., ink(0xffc298), 723);
    p.cirrus((258., 98.), 78., ink(0xffd79c), 871);
    p.disc(sun, 43., ink(0xfffcdc), ink(0xffefaa));
    p.ridge(
        &[
            (0., 126.),
            (30., 134.),
            (45., 128.),
            (99., 160.),
            (155., 181.),
            (192., 176.),
            (257., 153.),
            (285., 157.),
            (350., 128.),
            (419., 137.),
            (469., 103.),
            (512., 114.),
        ],
        179.,
        [0xca6d70, 0xfaa471, 0xffbf83],
        5.,
        192,
    );
    p.ridge(
        &[
            (0., 147.),
            (22., 148.),
            (67., 166.),
            (140., 181.),
            (202., 184.),
            (279., 167.),
            (321., 153.),
            (368., 171.),
            (453., 142.),
            (512., 120.),
        ],
        180.,
        [0x9e5166, 0xcc6963, 0xef9365],
        4.,
        231,
    );
    p.water(177., sun.0, [0xffbc83, 0x934167, 0xfff7bd, 0xffb030], 417);
    p.birds(
        &[
            (201., 75., 6.5),
            (227., 66., 9.),
            (251., 76., 5.),
            (240., 89., 3.),
            (273., 70., 4.5),
        ],
        ink(0x6d394d),
    );
    p.polygon(
        &[
            (0., 164.),
            (41., 174.),
            (66., 177.),
            (93., 184.),
            (0., 186.),
        ],
        ink(0x804055),
    );
    lighthouse(p);
    let rock = ink(0x492239);
    p.polygon(
        &[
            (237., 266.),
            (271., 239.),
            (285., 233.),
            (292., 211.),
            (310., 210.),
            (327., 182.),
            (363., 180.),
            (388., 183.),
            (420., 179.),
            (446., 183.),
            (469., 163.),
            (512., 174.),
            (512., 288.),
            (246., 288.),
        ],
        rock,
    );
    p.polygon(
        &[
            (239., 267.),
            (274., 237.),
            (285., 234.),
            (294., 210.),
            (312., 209.),
            (326., 182.),
            (368., 180.),
            (348., 193.),
            (325., 198.),
            (314., 226.),
            (282., 263.),
        ],
        ink(0xac4f4e),
    );
    p.polygon(
        &[(280., 246.), (299., 216.), (307., 213.), (295., 237.)],
        ink(0xe18a5f),
    );
    p.polygon(
        &[
            (350., 224.),
            (375., 188.),
            (399., 193.),
            (384., 196.),
            (376., 214.),
        ],
        ink(0x85404c),
    );
    p.polygon(
        &[
            (349., 288.),
            (386., 247.),
            (398., 235.),
            (453., 226.),
            (459., 212.),
            (512., 177.),
            (512., 288.),
        ],
        ink(0x2e2039),
    );
    p.polygon(
        &[
            (0., 255.),
            (43., 268.),
            (61., 264.),
            (115., 288.),
            (0., 288.),
        ],
        ink(0x592742),
    );
    let mut dice = Dice(3689);
    for _ in 0..65 {
        let x = dice.range(329., 518.);
        let y = 184. - (x - 440.).max(0.) * 0.15 + dice.range(-1., 3.);
        p.oval((x, y), dice.range(1.5, 7.), dice.range(1.5, 6.), rock, 1.);
    }
    // 逆光的岩缝和滩涂上零星的白浪。
    for (a, b) in [
        ((339., 204.), (284., 278.)),
        ((367., 215.), (321., 284.)),
        ((442., 198.), (425., 225.)),
        ((499., 219.), (449., 265.)),
    ] {
        for _ in 0..16 {
            let t = dice.range(0., 0.9);
            let length = dice.range(0.07, 0.3);
            let shift = dice.range(-8., 10.);
            let pt = |u: f32| (a.0 + shift + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
            p.line(
                pt(t),
                pt(t + length),
                dice.range(0.55, 2.),
                ink(0xff9c67),
                dice.range(0.10, 0.28),
            );
        }
    }
    for (x, y, w) in [
        (249., 254., 22.),
        (221., 265., 37.),
        (273., 229., 15.),
        (213., 279., 30.),
    ] {
        for _ in 0..10 {
            let u = dice.range(-1., 1.);
            let v = dice.range(-2., 2.);
            p.oval(
                (x + u * w, y + v),
                dice.range(2., 10.),
                0.8,
                ink(0xffd9a1),
                0.7,
            );
        }
    }
    for _ in 0..68 {
        let x = dice.range(0., 90.);
        let y = 257. + 0.31 * x;
        let h = dice.range(3., 15.);
        p.line(
            (x, y),
            (x + dice.range(-10., 5.), y - h),
            dice.range(0.7, 1.6),
            ink(0x592742),
            0.96,
        );
    }
}

pub fn landscape(kind: usize, width: u32, height: u32) -> Vec<u8> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let Some(area) = (width as usize).checked_mul(height as usize) else {
        return Vec::new();
    };
    let mut pixels = Vec::new();
    if pixels.try_reserve_exact(area).is_err() {
        return Vec::new();
    }
    pixels.resize(area, Ink::default());
    let mut print = Print {
        width: width as usize,
        sx: width as f32 / 512.,
        sy: height as f32 / 288.,
        pixels,
    };
    match kind % 3 {
        0 => evening(&mut print),
        1 => night(&mut print),
        _ => morning(&mut print),
    }
    print.finish()
}

#[cfg(test)]
mod tests {
    use super::landscape;

    #[test]
    fn handles_empty_and_tiny_targets() {
        assert!(landscape(0, 0, 288).is_empty());
        assert!(landscape(0, 512, 0).is_empty());
        for kind in 0..3 {
            assert_eq!(landscape(kind, 1, 1).len(), 4);
        }
    }

    #[test]
    fn three_distinct_repeatable_opaque_prints() {
        let drawings = [0, 1, 2].map(|kind| landscape(kind, 109, 61));
        for (kind, rgba) in drawings.iter().enumerate() {
            assert_eq!(rgba.len(), 109 * 61 * 4);
            assert!(rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));
            assert_eq!(rgba, &landscape(kind + 3, 109, 61));
            assert_ne!(rgba, &drawings[(kind + 1) % 3]);
        }
    }
}
