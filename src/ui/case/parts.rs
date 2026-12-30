//! Железо внутри корпуса. Размеры взяты у настоящих деталей: плата ATX, башня 120×45×152, карта на 2,5 слота.
use super::super::theme::*;
use super::air::heat_color;
use super::scene::*;
use eframe::egui::*;

/// Внутренний объём: глубина корпуса, верх кожуха блока питания, дно.
pub const WIDTH: f32 = 500.0;
pub const DECK: f32 = 355.0;
pub const FLOOR: f32 = 424.0;

/// Процессор стоит здесь.
pub const SOCKET: V = v(104.0, 116.0, 14.0);
pub const TOWER: Bx = bx((80.0, 126.0), (54.0, 178.0), (46.0, 168.0));
pub const CARD: Bx = bx((4.0, 316.0), (208.0, 258.0), (14.0, 142.0));
const BOARD_BOX: Bx = bx((8.0, 252.0), (40.0, 345.0), (4.0, 7.0));
pub const RAM: Bx = bx((166.0, 204.0), (50.0, 183.0), (7.0, 46.0));

const X: V = v(1.0, 0.0, 0.0);
const Y: V = v(0.0, 1.0, 0.0);
const Z: V = v(0.0, 0.0, 1.0);

/// Стенки, поддон и решётки.
pub fn room(s: &mut Draft) {
    let (w, d, h) = (WIDTH, GLASS, DECK);
    let tone = |k: f32| lit(CHAMBER, k);
    let quad = |s: &mut Draft, p: [V; 4], c: [f32; 4]| {
        let pts = p.map(|p| s.at(p));
        s.poly(&pts, |i| tone(c[i]));
    };
    // Поддон светлее у переднего верха: оттуда падает свет.
    quad(s, [v(0.0, 0.0, 0.0), v(w, 0.0, 0.0), v(w, h, 0.0), v(0.0, h, 0.0)], [1.12, 1.45, 1.05, 0.85]);
    quad(s, [v(0.0, 0.0, 0.0), v(0.0, 0.0, d), v(0.0, h, d), v(0.0, h, 0.0)], [0.95, 1.5, 1.2, 0.75]);
    quad(s, [v(w, 0.0, 0.0), v(w, 0.0, d), v(w, h, d), v(w, h, 0.0)], [0.75, 1.0, 0.8, 0.6]);
    quad(s, [v(0.0, 0.0, 0.0), v(w, 0.0, 0.0), v(w, 0.0, d), v(0.0, 0.0, d)], [0.72, 0.95, 1.55, 1.25]);

    // Перфорация крыши и передней стенки.
    let hole = lit(CHAMBER, 0.42);
    for i in 0..48 {
        let x = 90.0 + 8.0 * i as f32;
        for j in 0..11 {
            let z = 44.0 + 12.0 * j as f32;
            s.line(v(x, 0.0, z), v(x, 0.0, z + 7.0), 1.3, hole);
        }
    }
    // Полозья, к которым крепятся вентиляторы.
    for z in [38.0, 181.0] {
        for i in 0..6 {
            let x = 92.0 + 65.0 * i as f32;
            s.line(v(x, 0.0, z), v(x + 52.0, 0.0, z), s.mm(v(x, 0.0, z), 4.0), hole);
        }
    }
    for i in 0..22 {
        let y = 12.0 + 15.6 * i as f32;
        for j in 0..7 {
            let z = 36.0 + 18.0 * j as f32;
            s.line(v(w, y, z), v(w, y, z + 11.0), 1.4, hole);
        }
    }
    let rim = EDGE.gamma_multiply(0.8);
    for (a, b) in [((0.0, 0.0), (w, 0.0)), ((0.0, 0.0), (0.0, h)), ((w, 0.0), (w, h))] {
        s.line(v(a.0, a.1, 0.0), v(b.0, b.1, 0.0), 1.0, rim);
    }
    for x in [0.0, w] {
        s.line(v(x, 0.0, 0.0), v(x, 0.0, d), 1.0, rim);
    }

    // Решётка задней стенки, панель портов и заглушки слотов.
    for i in 0..9 {
        let y = 56.0 + 14.0 * i as f32;
        s.line(v(0.0, y, 62.0), v(0.0, y, 172.0), 1.4, hole);
    }
    s.face(&[v(0.0, 46.0, 8.0), v(0.0, 46.0, 52.0), v(0.0, 200.0, 52.0), v(0.0, 200.0, 8.0)], lit(PART, 0.9));
    for (y, h, z) in [(54.0, 20.0, 30.0), (80.0, 14.0, 24.0), (98.0, 14.0, 24.0), (118.0, 16.0, 22.0), (142.0, 14.0, 24.0), (164.0, 26.0, 20.0)] {
        s.face(&[v(0.0, y, 16.0), v(0.0, y, 16.0 + z), v(0.0, y + h, 16.0 + z), v(0.0, y + h, 16.0)], lit(CHAMBER, 0.55));
    }
    for i in 0..7 {
        let y = 209.0 + 20.3 * i as f32;
        s.face(&[v(0.0, y, 12.0), v(0.0, y, 128.0), v(0.0, y + 16.0, 128.0), v(0.0, y + 16.0, 12.0)], lit(PART, 0.78));
        s.line(v(0.0, y, 12.0), v(0.0, y, 128.0), 1.0, EDGE.gamma_multiply(0.7));
        s.disc(v(0.0, y + 8.0, 136.0), Y, Z, 3.6, lit(EDGE, 1.1));
    }

    // Вырезы под провода справа от платы.
    for (a, b) in [(64.0, 150.0), (232.0, 318.0)] {
        let r = 7.0;
        let x = 272.0;
        s.face(&[v(x, a, 0.0), v(x + r, a - r, 0.0), v(x + 2.0 * r, a, 0.0), v(x + 2.0 * r, b, 0.0), v(x + r, b + r, 0.0), v(x, b, 0.0)], lit(CHAMBER, 0.5));
        s.line(v(x + 2.0 * r, a, 0.0), v(x + 2.0 * r, b, 0.0), 1.0, EDGE.gamma_multiply(0.7));
    }
}

/// Рёбра вдоль x на лицевой стороне радиатора.
fn finned(s: &mut Draft, b: Bx, n: usize, along_x: bool) {
    s.block(b, PART, EDGE);
    for i in 1..n {
        let q = i as f32 / n as f32;
        let (p, e) = if along_x {
            let y = b.lo.y + (b.hi.y - b.lo.y) * q;
            (v(b.lo.x + 1.0, y, b.hi.z), v(b.hi.x - 1.0, y, b.hi.z))
        } else {
            let x = b.lo.x + (b.hi.x - b.lo.x) * q;
            (v(x, b.lo.y + 1.0, b.hi.z), v(x, b.hi.y - 1.0, b.hi.z))
        };
        s.line(p, e, 1.3, lit(PART, 0.55));
    }
}

pub fn board(s: &mut Draft) {
    s.glow(v(140.0, 200.0, 0.0), X * 190.0, Y * 210.0, Color32::from_black_alpha(90));
    s.block(BOARD_BOX, lit(BOARD, 1.12), lit(EDGE, 1.1));
    let z = BOARD_BOX.hi.z;
    // Дорожки к памяти и слоту.
    for i in 0..7 {
        let o = i as f32 * 5.0;
        let p = [v(130.0, 96.0 + o, z), v(150.0, 96.0 + o, z), v(166.0, 88.0 + o * 1.4, z)].map(|p| s.at(p));
        s.path(&p, 1.0, |_| EDGE.gamma_multiply(0.45));
        let p = [v(84.0 + o * 1.6, 146.0, z), v(84.0 + o * 1.6, 186.0, z), v(70.0 + o * 2.6, 204.0, z)].map(|p| s.at(p));
        s.path(&p, 1.0, |_| EDGE.gamma_multiply(0.45));
    }
    // Кожух портов и радиаторы питания буквой Г.
    s.block(bx((9.0, 28.0), (44.0, 198.0), (7.0, 44.0)), PART, EDGE);
    finned(s, bx((32.0, 54.0), (62.0, 172.0), (7.0, 34.0)), 9, true);
    finned(s, bx((62.0, 150.0), (43.0, 58.0), (7.0, 34.0)), 9, false);
    // Сокет с рамкой.
    s.block(bx((SOCKET.x - 27.0, SOCKET.x + 27.0), (SOCKET.y - 27.0, SOCKET.y + 27.0), (7.0, 13.0)), PART, EDGE);
    // Низ платы: слоты, накладка M.2, чипсет, порты.
    for y in [212.0, 316.0] {
        s.block(bx((54.0, 146.0), (y, y + 7.0), (7.0, 17.0)), lit(PART, 0.9), EDGE);
    }
    s.block(bx((52.0, 160.0), (276.0, 299.0), (7.0, 13.0)), lit(PART, 1.15), EDGE);
    s.disc(v(154.0, 287.5, 13.0), X, Y, 2.6, lit(CHAMBER, 0.6));
    s.block(bx((172.0, 232.0), (270.0, 328.0), (7.0, 16.0)), lit(PART, 1.15), EDGE);
    for i in 0..4 {
        let o = 12.0 * i as f32;
        s.line(v(178.0, 292.0 + o * 0.6, 16.0), v(196.0 + o, 274.0, 16.0), 1.2, lit(PART, 0.6));
    }
    s.disc(v(28.0, 306.0, 9.0), X, Y, 8.0, lit(PART, 1.5));
    for i in 0..3 {
        s.block(bx((240.0, 252.0), (232.0 + 19.0 * i as f32, 246.0 + 19.0 * i as f32), (7.0, 20.0)), lit(PART, 0.8), EDGE);
    }
}

pub fn memory(s: &mut Draft) {
    for i in 0..4 {
        let x = RAM.lo.x + 9.8 * i as f32;
        let tall = i % 2 == 1;
        let b = bx((x, x + if tall { 7.0 } else { 4.0 }), (RAM.lo.y, RAM.hi.y), (7.0, if tall { RAM.hi.z } else { 13.0 }));
        s.block(b, if tall { lit(PART, 1.7) } else { lit(PART, 0.8) }, if tall { lit(EDGE, 1.6) } else { EDGE });
    }
    // Питание платы: 24 провода уходят в вырез.
    s.block(bx((240.0, 252.0), (86.0, 138.0), (7.0, 24.0)), lit(PART, 0.8), EDGE);
    for i in 0..9 {
        let y = 89.5 + 5.7 * i as f32;
        cable(s, &[v(249.0, y, 24.0), v(258.0, y, 33.0), v(270.0, y + 1.0, 24.0), v(280.0, y + 2.0, 0.0)], 4.4, lit(PART, 1.25));
    }
}

/// Провод: тело и тонкий блик сверху.
fn cable(s: &mut Draft, way: &[V], thick: f32, c: Color32) {
    let n = way.len();
    let mut pts = vec![];
    for i in 0..n - 1 {
        let get = |j: isize| way[(i as isize + j).clamp(0, n as isize - 1) as usize];
        let (a, b, c, d) = (get(-1), get(0), get(1), get(2));
        for j in 0..8 + (i == n - 2) as usize {
            let t = j as f32 / 8.0;
            let p = b * 2.0 + (c - a) * t + (a * 2.0 - b * 5.0 + c * 4.0 - d) * (t * t) + (b * 3.0 - a - c * 3.0 + d) * (t * t * t);
            pts.push(p * 0.5);
        }
    }
    let flat: Vec<Pos2> = pts.iter().map(|p| s.at(*p)).collect();
    let w = s.mm(way[n / 2], thick);
    s.path(&flat, w + 1.6, |_| lit(CHAMBER, 0.55));
    s.path(&flat, w, |i| lit(c, 0.75 + 0.4 * (pts[i].z / 120.0).clamp(0.0, 1.0)));
    let up: Vec<Pos2> = flat.iter().map(|p| *p - vec2(0.0, w * 0.22)).collect();
    s.path(&up, (w * 0.3).max(1.0), |_| lit(c, 1.5).gamma_multiply(0.45));
}

/// Башня: трубки от подошвы, пачка рёбер, верхняя накладка с торцами трубок.
pub fn tower(s: &mut Draft, hot: f32) {
    let t = TOWER;
    s.glow(v(SOCKET.x, SOCKET.y + 14.0, 8.0), X * 80.0, Y * 92.0, Color32::from_black_alpha(120));
    s.block(bx((SOCKET.x - 22.0, SOCKET.x + 22.0), (SOCKET.y - 20.0, SOCKET.y + 20.0), (13.0, 26.0)), lit(FIN, 0.7), FIN);
    let warm = COPPER.lerp_to_gamma(heat_color(hot), 0.35 * hot);
    for i in 0..4 {
        let y = t.lo.y + 16.0 + 30.6 * i as f32;
        let x = SOCKET.x - 9.0 + 6.0 * i as f32;
        let mid = SOCKET.y + (y - SOCKET.y) * 0.35;
        cable(s, &[v(x, mid, 22.0), v(x, mid + (y - mid) * 0.6, 24.0), v(x, y, 34.0), v(x, y, t.lo.z + 2.0)], 6.0, warm);
    }
    let fin = FIN.lerp_to_gamma(heat_color(hot), 0.04 + 0.12 * hot);
    // Рёбра видны снизу и с торца: тонкие листы через четыре миллиметра.
    let n = 26;
    let dark = lit(CHAMBER, 0.55).lerp_to_gamma(heat_color(hot), 0.16 * hot);
    let (l, h) = (t.lo, t.hi);
    s.face(&[v(l.x, h.y, l.z), v(h.x, h.y, l.z), v(h.x, h.y, h.z), v(l.x, h.y, h.z)], dark);
    s.face(&[v(h.x, l.y, l.z), v(h.x, h.y, l.z), v(h.x, h.y, h.z), v(h.x, l.y, h.z)], dark);
    for i in 0..n {
        let z = l.z + (h.z - l.z) * i as f32 / n as f32;
        let k = 0.45 + 0.35 * i as f32 / n as f32;
        s.line(v(l.x, h.y, z), v(h.x, h.y, z), 1.2, lit(fin, k));
        s.line(v(h.x, l.y, z), v(h.x, h.y, z), 1.1, lit(fin, k * 1.1));
    }
    // Верхний лист с отогнутыми краями и торцами трубок в два ряда.
    let cap = bx((l.x, h.x), (l.y, h.y), (h.z - 3.0, h.z + 2.0));
    s.block(cap, lit(fin, 0.82), lit(FIN, 1.35));
    let z = cap.hi.z;
    let q = [v(l.x, l.y, z), v(h.x, l.y, z), v(h.x, h.y, z), v(l.x, h.y, z)].map(|p| s.at(p));
    s.poly(&q, |i| lit(fin, [0.88, 1.0, 0.74, 0.66][i]));
    s.line(v(l.x, l.y, z), v(h.x, l.y, z), 1.2, lit(FIN, 1.4));
    s.line(v(l.x + 5.0, l.y + 5.0, z), v(l.x + 5.0, h.y - 5.0, z), 1.0, lit(fin, 0.6));
    s.line(v(h.x - 5.0, l.y + 5.0, z), v(h.x - 5.0, h.y - 5.0, z), 1.0, lit(fin, 1.1));
    s.line(v(l.x, h.y, z), v(h.x, h.y, z), 1.0, lit(fin, 0.5));
    for i in 0..4 {
        for side in [-1.0, 1.0] {
            let c = v((l.x + h.x) / 2.0 + side * 9.5, l.y + 17.0 + 30.0 * i as f32 + side * 5.5, z);
            s.disc(c + v(0.0, 1.0, 0.0), X, Y, 5.6, lit(fin, 0.42));
            s.disc(c, X, Y, 4.6, lit(warm, 0.82));
            s.disc(c + v(0.4, -0.8, 0.0), X, Y, 2.7, lit(warm, 1.08));
        }
    }
}

/// Скоба, которая держит вентилятор на башне.
pub fn clips(s: &mut Draft, front: bool) {
    let (a, b) = if front { (TOWER.hi.x - 14.0, TOWER.hi.x + 25.0) } else { (TOWER.lo.x + 14.0, TOWER.lo.x - 25.0) };
    for y in [TOWER.lo.y + 26.0, TOWER.hi.y - 26.0] {
        let p = [v(a, y, TOWER.hi.z + 3.0), v(b, y, TOWER.hi.z + 1.0)].map(|p| s.at(p));
        s.path(&p, 1.6, |_| lit(FIN, 1.35));
    }
}

/// Водоблок и шланги к радиатору под крышей.
pub fn water_loop(s: &mut Draft) {
    let c = SOCKET;
    s.glow(v(c.x, c.y + 10.0, 8.0), X * 74.0, Y * 74.0, Color32::from_black_alpha(120));
    for i in 0..2 {
        let o = i as f32;
        cable(s, &[v(c.x + 32.0, c.y - 14.0 + 16.0 * o, 46.0), v(c.x + 84.0, c.y - 14.0 + 20.0 * o, 62.0), v(218.0 + 20.0 * o, 78.0 + 12.0 * o, 46.0), v(222.0 + 20.0 * o, 26.0, 40.0)], 11.0, lit(PART, 1.25));
    }
    let b = bx((96.0, 384.0), (0.0, 27.0), (48.0, 170.0));
    s.block(b, lit(PART, 1.1), EDGE);
    for i in 1..48 {
        let x = 96.0 + 6.0 * i as f32;
        s.line(v(x, 27.0, 54.0), v(x, 27.0, 164.0), 1.0, lit(FIN, 0.45));
    }
    s.block(bx((c.x - 35.0, c.x + 35.0), (c.y - 35.0, c.y + 35.0), (13.0, 58.0)), lit(PART, 1.2), EDGE);
}

/// Видеокарта: кожух, пластина сверху, планка на задней стенке. Вентиляторы ставятся в неё снизу.
pub fn card(s: &mut Draft, hot: f32) {
    let (l, h, z) = (CARD.lo, CARD.hi, CARD.hi.z);
    s.glow(v(170.0, 262.0, 3.0), X * 190.0, Y * 60.0, Color32::from_black_alpha(130));
    // Планка с винтами.
    s.face(&[v(1.0, 204.0, 10.0), v(1.0, 204.0, 132.0), v(1.0, 262.0, 132.0), v(1.0, 262.0, 10.0)], lit(FIN, 0.55));
    let body = lit(PART, 1.12);
    // Низ кожуха, наружу глядят вентиляторы.
    let q = [v(l.x, h.y, l.z), v(h.x, h.y, l.z), v(h.x - 5.0, h.y, h.z), v(l.x, h.y, h.z)].map(|p| s.at(p));
    s.poly(&q, |i| lit(body, [0.42, 0.42, 0.7, 0.7][i]));
    // Пластина платы.
    s.block(bx((l.x, h.x - 4.0), (l.y - 4.0, 212.0), (l.z, z - 1.0)), lit(PART, 1.3), lit(EDGE, 1.5));
    s.block(bx((-1.0, 4.0), (203.0, 262.0), (z - 12.0, z)), lit(FIN, 0.8), FIN);
    // Торец к стеклу: сверху между пластиной и кожухом видны рёбра.
    s.face(&[v(l.x, 212.0, z - 3.0), v(h.x - 8.0, 212.0, z - 3.0), v(h.x - 8.0, 224.0, z - 3.0), v(l.x, 224.0, z - 3.0)], lit(CHAMBER, 0.5).lerp_to_gamma(heat_color(hot), 0.10 + 0.40 * hot));
    for i in 0..76 {
        let x = l.x + 4.0 + 4.0 * i as f32;
        s.line(v(x, 212.0, z - 2.0), v(x, 224.0, z - 2.0), 1.0, lit(FIN, 0.62).lerp_to_gamma(heat_color(hot), 0.25 * hot));
    }
    let face = |s: &mut Draft, p: &[V], k: [f32; 2]| {
        let mid = p.iter().map(|p| p.y).sum::<f32>() / p.len() as f32;
        let pts: Vec<Pos2> = p.iter().map(|p| s.at(*p)).collect();
        s.poly(&pts, |i| lit(body, if p[i].y < mid { k[0] } else { k[1] }));
    };
    let r = h.x - 8.0;
    face(s, &[v(l.x, 224.0, z), v(r, 224.0, z), v(h.x - 1.0, 230.0, z), v(r + 3.0, h.y, z), v(l.x, h.y, z)], [1.18, 0.92]);
    // Накладка справа закрывает разъём питания, слева кожух скошен.
    face(s, &[v(238.0, 217.0, z), v(r, 217.0, z), v(r, 225.0, z), v(226.0, 225.0, z)], [1.25, 1.16]);
    let top = [v(l.x, 224.0, z), v(226.0, 224.0, z), v(238.0, 217.0, z), v(r, 217.0, z), v(r, 224.0, z), v(h.x - 1.0, 230.0, z)].map(|p| s.at(p));
    s.path(&top, 1.1, |_| lit(EDGE, 1.4));
    s.line(v(l.x, h.y, z), v(r + 3.0, h.y, z), 1.0, lit(EDGE, 1.1));
}

/// Кабель питания видеокарты: из торца к стеклу и вниз за плату.
pub fn card_power(s: &mut Draft) {
    let z = CARD.hi.z;
    s.block(bx((264.0, 296.0), (219.0, 231.0), (z, z + 11.0)), lit(CHAMBER, 0.9), EDGE);
    for i in 0..5 {
        let o = i as f32 * 6.0;
        cable(s, &[v(268.0 + o, 225.0, z + 9.0), v(279.0 + o, 228.0, z + 26.0), v(326.0 + o * 0.6, 262.0, z), v(330.0 + o * 0.4, 296.0, 60.0), v(286.0, 300.0 + o * 0.5, 0.0)], 4.6, lit(PART, 1.3));
    }
}

/// Кожух блока питания со стороны стекла.
pub fn shroud(s: &mut Draft) {
    let z = GLASS;
    let q = [v(0.0, DECK, z), v(WIDTH, DECK, z), v(WIDTH, FLOOR, z), v(0.0, FLOOR, z)].map(|p| s.at(p));
    s.poly(&q, |i| lit(BOARD, [1.02, 1.2, 0.92, 0.82][i]));
    s.line(v(0.0, DECK, z), v(WIDTH, DECK, z), 1.2, lit(EDGE, 1.25));
    // Вентиляция блока питания.
    for i in 0..13 {
        for j in 0..4 {
            let x = 330.0 + 11.5 * i as f32 + 5.75 * (j % 2) as f32;
            s.disc(v(x, 371.0 + 11.5 * j as f32, z), X, Y, 3.4, lit(CHAMBER, 0.62));
        }
    }
}

/// Передняя панель снаружи: шов и сетка, сквозь которую корпус дышит.
pub fn shell(s: &mut Draft, body: Color32, ink: Color32) {
    let z = GLASS;
    let mesh = body.lerp_to_gamma(ink, 0.55);
    s.line(v(WIDTH + 7.0, -11.0, z), v(WIDTH + 7.0, 436.0, z), 1.0, body.lerp_to_gamma(ink, 0.35));
    for i in 0..33 {
        for j in 0..2 {
            s.disc(v(WIDTH + 15.5 + 8.5 * j as f32, 6.0 + 12.6 * i as f32 + 6.3 * j as f32, z), X, Y, 2.5, mesh);
        }
    }
}
