//! Железо внутри корпуса. Размеры взяты у настоящих деталей: плата ATX 305×244, башня 124×46×158, карта 312×128 на 2,5 слота.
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

// Материалы. Сталь корпуса матовая, текстолит почти чёрный, радиаторы светлые: так детали не сливаются.
const STEEL: Color32 = Color32::from_rgb(0x40, 0x4F, 0x4B);
pub const VOID: Color32 = Color32::from_rgb(0x0A, 0x11, 0x10);
const PCB: Color32 = Color32::from_rgb(0x16, 0x20, 0x1F);
const TRACE: Color32 = Color32::from_rgb(0x38, 0x4C, 0x47);
const SILK: Color32 = Color32::from_rgb(0x8E, 0x9D, 0x97);
const ALU: Color32 = Color32::from_rgb(0x6C, 0x7A, 0x76);
const PLASTIC: Color32 = Color32::from_rgb(0x1D, 0x26, 0x25);
const ZINC: Color32 = Color32::from_rgb(0xA3, 0xAF, 0xAA);
const WIRE: Color32 = Color32::from_rgb(0x2B, 0x36, 0x34);

const X: V = v(1.0, 0.0, 0.0);
const Y: V = v(0.0, 1.0, 0.0);
const Z: V = v(0.0, 0.0, 1.0);

/// Стенки, поддон и решётки.
pub fn room(s: &mut Draft) {
    let (w, d, h) = (WIDTH, GLASS, DECK);
    // У стыков стенок свет теряется, поэтому углы темнее.
    let nook = |a: f32, l: f32| 0.62 + 0.38 * step(0.0, 70.0, a.min(l - a));
    s.sheet(v(0.0, 0.0, 0.0), X * w, Y * h, (24, 16), |p, q| {
        let far = ((p - 0.72).powi(2) * 1.1 + (q - 0.18).powi(2) * 0.9).sqrt();
        lit(STEEL, (1.02 - 0.72 * far) * nook(p * w, w) * nook(q * h, h * 1.4))
    });
    s.sheet(v(0.0, 0.0, 0.0), Z * d, Y * h, (8, 12), |p, q| lit(STEEL, (0.62 + 0.36 * p - 0.22 * q) * nook(p * d, 400.0) * nook(q * h, h * 1.4)));
    s.sheet(v(w, 0.0, 0.0), Z * d, Y * h, (8, 12), |p, q| lit(STEEL, (0.42 + 0.20 * p - 0.10 * q) * nook(p * d, 400.0) * nook(q * h, h * 1.4)));
    s.sheet(v(0.0, 0.0, 0.0), X * w, Z * d, (16, 8), |p, q| lit(STEEL, (0.40 + 0.18 * p + 0.16 * q) * nook(p * w, w) * nook(q * d, 400.0)));

    // Крыша: четыре ряда прорезей между двумя полозьями под вентиляторы.
    let lip = lit(STEEL, 1.05).gamma_multiply(0.7);
    for i in 0..9 {
        for j in 0..5 {
            let c = v(88.0 + 45.0 * i as f32, 0.0, 53.0 + 28.0 * j as f32);
            s.slot(c, X * 13.0, Z, 4.6, lit(VOID, 1.25), lip);
        }
    }
    for z in [32.0, 187.0] {
        for i in 0..6 {
            s.slot(v(110.0 + 66.0 * i as f32, 0.0, z), X * 24.0, Z, 1.7, VOID, lip);
        }
    }
    // Передняя стенка открыта: за рамой видна мелкая сетка.
    let hole = [v(w, 14.0, 20.0), v(w, 14.0, 180.0), v(w, h - 10.0, 180.0), v(w, h - 10.0, 20.0)];
    s.face(&hole, lit(VOID, 1.5));
    for i in 0..40 {
        let y = 18.0 + 8.4 * i as f32;
        s.line(v(w, y, 20.0), v(w, y, 180.0), 1.0, lit(STEEL, 0.62));
    }
    for z in [58.0, 100.0, 142.0] {
        s.line(v(w, 14.0, z), v(w, h - 10.0, z), 1.0, lit(STEEL, 0.62));
    }

    // Стыки листов.
    let (rim, gap) = (lit(STEEL, 1.35).gamma_multiply(0.55), VOID.gamma_multiply(0.7));
    for (a, b) in [((0.0, 0.0), (w, 0.0)), ((0.0, 0.0), (0.0, h)), ((w, 0.0), (w, h))] {
        s.line(v(a.0, a.1, 0.0), v(b.0, b.1, 0.0), 1.6, gap);
    }
    for x in [0.0, w] {
        s.line(v(x, 0.0, 0.0), v(x, 0.0, d), 1.2, gap);
    }

    // Задняя стенка: вытяжка, панель портов и заглушки слотов.
    for i in 0..11 {
        for j in 0..10 {
            let (y, z) = (62.0 + 11.0 * i as f32, 66.0 + 11.5 * j as f32 + 5.75 * (i % 2) as f32);
            if (y - 117.0).hypot(z - 118.0) < 53.0 {
                s.disc(v(0.0, y, z), Y, Z, 4.4, lit(VOID, 1.2));
            }
        }
    }
    s.face(&[v(0.0, 44.0, 8.0), v(0.0, 44.0, 52.0), v(0.0, 202.0, 52.0), v(0.0, 202.0, 8.0)], lit(ZINC, 0.52));
    for i in 0..7 {
        let y = 207.0 + 20.32 * i as f32;
        s.sheet(v(0.0, y, 12.0), Z * 116.0, Y * 17.0, (4, 1), |p, q| lit(STEEL, 0.95 + 0.35 * p - 0.18 * q));
        s.line(v(0.0, y + 17.8, 12.0), v(0.0, y + 17.8, 128.0), 1.4, VOID);
        for j in 0..5 {
            s.slot(v(0.0, y + 8.5, 26.0 + 21.0 * j as f32), Z * 6.0, Y, 2.0, VOID, rim);
        }
        s.disc(v(0.0, y + 8.5, 138.0), Y, Z, 4.0, lit(ZINC, 0.75));
        s.disc(v(0.0, y + 8.5, 138.0), Y, Z, 1.8, lit(ZINC, 0.4));
    }

    // Поддон: выштамповка, резиновые вводы для проводов справа от платы.
    let fold = 306.0;
    s.line(v(fold, 0.0, 0.0), v(fold, h, 0.0), 2.2, gap.gamma_multiply(0.8));
    s.line(v(fold + 2.2, 0.0, 0.0), v(fold + 2.2, h, 0.0), 1.0, rim);
    for (a, b) in [(66.0, 156.0), (226.0, 316.0)] {
        let c = v(279.0, (a + b) / 2.0, 0.0);
        let half = (b - a) / 2.0 - 11.0;
        s.slot(c, Y * half, X, 12.5, lit(PLASTIC, 0.85), rim);
        s.slot(c, Y * half, X, 8.5, VOID, lit(PLASTIC, 1.6));
        for i in 0..7 {
            let y = c.y - half + half * i as f32 / 3.0;
            s.line(v(271.0, y, 0.0), v(287.0, y, 0.0), 1.0, lit(PLASTIC, 1.3));
        }
    }
    // Ушки под стяжки у нижнего ввода, где проводов больше всего.
    for y in [212.0, 236.0, 300.0, 324.0] {
        s.slot(v(256.0, y, 0.0), Y * 3.5, X, 1.3, VOID, rim);
    }
}

/// Радиатор платы: брусок с прорезями, на ребрах свет.
fn finned(s: &mut Draft, b: Bx, n: usize, along_x: bool) {
    s.block(b, ALU, lit(ALU, 1.6));
    let (l, h) = (b.lo, b.hi);
    s.sheet(v(l.x, l.y, h.z), X * (h.x - l.x), Y * (h.y - l.y), (3, 3), |p, q| lit(ALU, 1.12 - 0.22 * q - 0.10 * p));
    for i in 1..n {
        let q = i as f32 / n as f32;
        let (a, e, o) = if along_x {
            let y = l.y + (h.y - l.y) * q;
            (v(l.x + 2.0, y, h.z), v(h.x, y, h.z), Y)
        } else {
            let x = l.x + (h.x - l.x) * q;
            (v(x, l.y + 2.0, h.z), v(x, h.y, h.z), X)
        };
        s.line(a, e, 1.7, lit(ALU, 0.38));
        s.line(a + o * 1.8, e + o * 1.8, 1.0, lit(ALU, 1.45).gamma_multiply(0.8));
    }
}

/// Плата целиком, без памяти и кулера.
pub fn board(s: &mut Draft) {
    let (l, h) = (BOARD_BOX.lo, BOARD_BOX.hi);
    s.shadow(v(l.x - 4.0, l.y + 6.0, 0.0), X * 254.0, Y * 306.0, 14.0, 0.62);
    s.block(BOARD_BOX, lit(PCB, 1.5), lit(TRACE, 1.6));
    let z = h.z;
    s.sheet(v(l.x, l.y, z), X * (h.x - l.x), Y * (h.y - l.y), (6, 8), |p, q| lit(PCB, 0.95 + 0.45 * p - 0.25 * q));

    // Дорожки: к памяти идут пучком, к слоту спускаются.
    for i in 0..11 {
        let o = i as f32;
        let p = [v(130.0, 92.0 + o * 4.4, z), v(146.0, 92.0 + o * 4.4, z), v(164.0, 74.0 + o * 8.0, z)].map(|p| s.at(p));
        s.path(&p, 1.0, |_| TRACE.gamma_multiply(0.8));
        let p = [v(74.0 + o * 5.0, 144.0, z), v(74.0 + o * 5.0, 172.0, z), v(60.0 + o * 7.6, 194.0, z), v(60.0 + o * 7.6, 208.0, z)].map(|p| s.at(p));
        s.path(&p, 1.0, |_| TRACE.gamma_multiply(0.8));
        let p = [v(168.0 + o * 4.6, 262.0, z), v(168.0 + o * 4.6, 268.0, z)].map(|p| s.at(p));
        s.path(&p, 1.0, |_| TRACE.gamma_multiply(0.8));
    }
    // Стойки, которыми плата прикручена к поддону.
    for (x, y) in [(158.0, 46.5), (244.0, 46.5), (14.0, 203.0), (158.0, 203.0), (244.0, 203.0), (14.0, 338.0), (158.0, 338.0), (244.0, 338.0)] {
        s.disc(v(x, y, z), X, Y, 4.4, lit(ZINC, 0.45));
        s.disc(v(x, y, z), X, Y, 3.0, lit(ZINC, 0.8));
        s.line(v(x - 1.8, y, z), v(x + 1.8, y, z), 1.0, lit(ZINC, 0.3));
    }

    // Кожух портов и радиаторы питания буквой Г, перед ними ряд дросселей.
    s.shadow(v(9.0, 50.0, z), X * 52.0, Y * 158.0, 10.0, 0.6);
    s.shadow(v(62.0, 46.0, z), X * 92.0, Y * 24.0, 8.0, 0.6);
    s.block(bx((9.0, 29.0), (44.0, 198.0), (7.0, 44.0)), lit(PLASTIC, 1.5), lit(ALU, 0.9));
    finned(s, bx((33.0, 55.0), (64.0, 172.0), (7.0, 34.0)), 13, true);
    finned(s, bx((62.0, 150.0), (43.0, 58.0), (7.0, 34.0)), 11, false);
    for i in 0..8 {
        let y = 70.0 + 12.6 * i as f32;
        s.block(bx((58.0, 67.0), (y, y + 9.0), (7.0, 13.0)), lit(ALU, 0.62), lit(ALU, 1.1));
    }
    // Сокет: рамка, крышка процессора, рычаг.
    s.block(bx((SOCKET.x - 29.0, SOCKET.x + 27.0), (SOCKET.y - 30.0, SOCKET.y + 30.0), (7.0, 12.0)), lit(ZINC, 0.42), lit(ZINC, 0.8));
    s.block(bx((SOCKET.x - 19.0, SOCKET.x + 19.0), (SOCKET.y - 19.0, SOCKET.y + 19.0), (12.0, 14.0)), lit(ZINC, 0.8), ZINC);

    // Питание процессора в верхнем углу.
    s.block(bx((34.0, 58.0), (43.0, 55.0), (7.0, 22.0)), lit(PLASTIC, 0.9), lit(PLASTIC, 2.0));

    // Слоты: первый под картой в стальной оправе, ниже ещё два.
    s.block(bx((54.0, 146.0), (212.0, 220.0), (7.0, 18.0)), lit(ZINC, 0.55), lit(ZINC, 0.9));
    for (y, x) in [(259.0, 82.0), (318.0, 146.0)] {
        s.shadow(v(52.0, y + 4.0, z), X * (x - 48.0), Y * 9.0, 5.0, 0.5);
        s.block(bx((54.0, x), (y, y + 7.5), (7.0, 18.0)), lit(PLASTIC, 1.25), lit(ALU, 0.8));
        s.line(v(57.0, y + 3.7, 18.0), v(x - 3.0, y + 3.7, 18.0), 1.6, VOID);
    }
    // Накладка M.2 и радиатор чипсета.
    for b in [bx((52.0, 152.0), (280.0, 304.0), (7.0, 14.0)), bx((170.0, 232.0), (270.0, 330.0), (7.0, 17.0))] {
        let (l, h) = (b.lo, b.hi);
        s.shadow(v(l.x - 2.0, l.y + 5.0, z), X * (h.x - l.x + 3.0), Y * (h.y - l.y + 2.0), 8.0, 0.6);
        s.block(b, lit(ALU, 0.72), lit(ALU, 1.35));
        s.sheet(v(l.x, l.y, h.z), X * (h.x - l.x), Y * (h.y - l.y), (6, 4), |p, q| lit(ALU, 0.62 + 0.24 * (1.0 - q) + 0.16 * (1.0 - (p - q * 0.4 - 0.35).abs() * 3.0).max(0.0)));
    }
    s.disc(v(146.0, 292.0, 14.0), X, Y, 2.8, lit(ALU, 0.35));
    for i in 0..4 {
        let o = 9.0 * i as f32;
        s.line(v(178.0 + o, 322.0, 17.0), v(196.0 + o, 278.0, 17.0), 1.3, lit(ALU, 0.36));
    }
    // Батарейка, конденсаторы звука и разъёмы у нижнего края.
    s.disc(v(28.0, 296.0, 8.0), X, Y, 11.0, lit(PLASTIC, 1.2));
    s.disc(v(28.0, 296.0, 10.0), X, Y, 9.6, lit(ZINC, 0.72));
    s.disc(v(27.6, 295.6, 10.0), X, Y, 7.6, lit(ZINC, 0.86));
    for i in 0..4 {
        let c = v(20.0 + 9.0 * (i % 2) as f32, 318.0 + 9.5 * (i / 2) as f32, 7.0);
        s.disc(c, X, Y, 3.8, lit(PLASTIC, 0.8));
        s.disc(c + Z * 9.0, X, Y, 3.6, lit(ZINC, 0.6));
        s.line(c + v(-2.2, 1.2, 9.0), c + v(2.2, 1.2, 9.0), 1.0, lit(ZINC, 0.3));
    }
    for i in 0..5 {
        let x = 44.0 + 21.0 * i as f32;
        s.block(bx((x, x + 15.0), (334.0, 341.0), (7.0, 16.0)), lit(PLASTIC, 1.1), lit(PLASTIC, 2.2));
    }
    // Порты накопителей сбоку.
    for i in 0..3 {
        let y = 226.0 + 15.0 * i as f32;
        s.block(bx((238.0, 252.0), (y, y + 11.0), (7.0, 20.0)), lit(PLASTIC, 1.2), lit(ALU, 0.75));
    }
    // Шелкография: рамка сокета и подписи, мельче, чем можно прочесть.
    for (x, y, w) in [(172.0, 192.0, 26.0), (212.0, 192.0, 12.0), (100.0, 310.0, 30.0), (214.0, 338.0, 18.0), (208.0, 70.0, 16.0), (208.0, 74.0, 10.0)] {
        s.line(v(x, y, z), v(x + w, y, z), 1.0, SILK.gamma_multiply(0.45));
    }
}

pub fn memory(s: &mut Draft) {
    s.shadow(v(RAM.lo.x - 6.0, RAM.lo.y, 7.0), X * 44.0, Y * 140.0, 9.0, 0.6);
    for i in 0..4 {
        let x = RAM.lo.x + 9.6 * i as f32;
        s.block(bx((x - 0.5, x + 6.5), (RAM.lo.y - 3.0, RAM.hi.y + 3.0), (7.0, 13.0)), lit(PLASTIC, 1.1), lit(PLASTIC, 2.2));
        for y in [RAM.lo.y - 5.0, RAM.hi.y] {
            s.block(bx((x, x + 6.0), (y, y + 5.0), (7.0, 19.0)), lit(PLASTIC, 1.6), lit(ALU, 0.8));
        }
        if i % 2 == 0 {
            continue;
        }
        // Планка в радиаторе: бок к глазу, сверху гребень с двумя скосами.
        let (l, h) = (v(x, RAM.lo.y, 13.0), v(x + 6.4, RAM.hi.y, RAM.hi.z));
        s.sheet(v(h.x, l.y, l.z), Z * (h.z - l.z), Y * (h.y - l.y), (4, 10), |p, q| lit(ALU, 0.50 + 0.30 * p + 0.22 * (1.0 - (q - 0.28).abs() * 3.2).max(0.0)));
        for (a, b) in [(18.0, 50.0), (58.0, 76.0), (84.0, 116.0)] {
            s.line(v(h.x, l.y + a, l.z + 17.0), v(h.x, l.y + b, l.z + 17.0), 1.2, lit(ALU, 0.34));
        }
        s.sheet(v(l.x, l.y, h.z), X * (h.x - l.x), Y * (h.y - l.y), (1, 8), |p, q| lit(ZINC, 0.98 - 0.32 * q - 0.10 * p));
        s.line(v(l.x, l.y, h.z), v(l.x, h.y, h.z), 1.0, lit(ZINC, 0.55));
        s.line(v(h.x, l.y, h.z), v(h.x, h.y, h.z), 1.0, lit(ZINC, 1.15));
        s.line(v(h.x, h.y, l.z), v(h.x, h.y, h.z), 1.0, lit(ALU, 0.4));
        let m = (l.y + h.y) / 2.0;
        s.line(v(l.x + 3.2, m - 20.0, h.z), v(l.x + 3.2, m + 20.0, h.z), s.mm(v(x, m, h.z), 2.0), lit(PLASTIC, 1.2));
    }
    // Питание платы: разъём и плоская коса, которая уходит в ввод.
    s.shadow(v(234.0, 88.0, 7.0), X * 20.0, Y * 60.0, 7.0, 0.6);
    s.block(bx((238.0, 250.0), (84.0, 138.0), (7.0, 26.0)), lit(PLASTIC, 1.0), lit(ALU, 0.8));
    s.shadow(v(252.0, 92.0, 0.0), X * 26.0, Y * 60.0, 9.0, 0.6);
    for i in 0..10 {
        let y = 87.6 + 5.2 * i as f32;
        cable(s, &[v(246.0, y, 27.0), v(256.0, y, 38.0), v(272.0, y + 1.0, 30.0), v(281.0, y + 2.0, 0.0)], 4.9, WIRE);
    }
}

/// Провод: круглое тело с тенью по краям и мягким бликом сверху.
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
    // Кто ближе к плате, тот в тени.
    let lift = |i: usize| 0.45 + 0.75 * step(0.0, 60.0, pts[i].z);
    s.path(&flat, w + 0.8, |_| VOID.gamma_multiply(0.85));
    s.path(&flat, w - 0.6, |i| lit(c, 1.1 * lift(i)));
    let up: Vec<Pos2> = flat.iter().map(|p| *p - vec2(w * 0.08, w * 0.20)).collect();
    s.path(&up, (w * 0.34).max(1.0), |i| lit(c, 2.1).gamma_multiply(0.55 * lift(i)));
}

/// Башня: трубки от подошвы, пачка рёбер, верхний лист с торцами трубок.
pub fn tower(s: &mut Draft, hot: f32) {
    let (l, h) = (TOWER.lo, TOWER.hi);
    s.shadow(v(l.x - 6.0, l.y + 20.0, 8.0), X * 74.0, Y * 132.0, 22.0, 0.72);
    s.block(bx((SOCKET.x - 24.0, SOCKET.x + 24.0), (SOCKET.y - 42.0, SOCKET.y + 42.0), (14.0, 18.0)), lit(ZINC, 0.5), lit(ZINC, 0.9));
    s.block(bx((SOCKET.x - 20.0, SOCKET.x + 20.0), (SOCKET.y - 20.0, SOCKET.y + 20.0), (14.0, 27.0)), lit(ZINC, 0.72), ZINC);
    // Медь под никелем: оттенок остался, краснота ушла.
    let warm = COPPER.lerp_to_gamma(FIN, 0.38).lerp_to_gamma(heat_color(hot), 0.25 * hot);
    for i in 0..4 {
        for side in [-1.0, 1.0] {
            let (x, y) = pipe(i, side);
            let mid = SOCKET.y + (y - SOCKET.y) * 0.34;
            cable(s, &[v(x, mid, 21.0), v(x, mid + (y - mid) * 0.6, 23.0), v(x, y, 35.0), v(x, y, l.z + 3.0)], 6.0, lit(warm, 0.62));
        }
    }

    // Рёбра видны снизу и с торца. Шаг взят так, чтобы они не сливались в серое.
    let fin = FIN.lerp_to_gamma(heat_color(hot), 0.04 + 0.12 * hot);
    let gap = lit(VOID, 1.6).lerp_to_gamma(heat_color(hot), 0.22 * hot);
    s.face(&[v(l.x, h.y, l.z), v(h.x, h.y, l.z), v(h.x, h.y, h.z), v(l.x, h.y, h.z)], gap);
    s.face(&[v(h.x, l.y, l.z), v(h.x, h.y, l.z), v(h.x, h.y, h.z), v(h.x, l.y, h.z)], gap);
    let n = 27;
    for i in 0..n {
        let q = i as f32 / n as f32;
        let z = l.z + (h.z - l.z) * q;
        let k = 0.50 + 0.55 * q;
        // Край листа волнистый: выемка под скобу делит его на два зуба.
        let cut = |x: f32| h.y - 2.6 * step(8.0, 4.0, (x - (l.x + h.x) / 2.0).abs());
        let edge: Vec<Pos2> = (0..=8).map(|j| l.x + (h.x - l.x) * j as f32 / 8.0).map(|x| s.at(v(x, cut(x), z))).collect();
        s.path(&edge, 1.35, |j| lit(fin, k * (0.72 + 0.05 * j as f32)));
        s.line(v(h.x, l.y, z), v(h.x, h.y, z), 1.2, lit(fin, k * 0.92));
    }

    // Верхний лист: шлифованный алюминий, кант отогнут.
    let z = h.z + 1.5;
    let (cx, w, t) = ((l.x + h.x) / 2.0, h.x - l.x, h.y - l.y);
    s.block(bx((l.x, h.x), (l.y, h.y), (h.z - 2.0, z)), lit(fin, 0.7), lit(FIN, 1.3));
    s.sheet(v(l.x, l.y, z), X * w, Y * t, (8, 14), |p, q| {
        let sheen = (1.0 - (q - 0.24 - 0.10 * p).abs() * 3.6).max(0.0);
        lit(fin, 0.72 + 0.12 * p - 0.14 * q + 0.42 * sheen * sheen)
    });
    let ring = |s: &mut Draft, d: f32, w: f32, c: Color32| {
        let p = [v(l.x + d, l.y + d, z), v(h.x - d, l.y + d, z), v(h.x - d, h.y - d, z), v(l.x + d, h.y - d, z), v(l.x + d, l.y + d, z)].map(|p| s.at(p));
        s.path(&p, w, |_| c);
    };
    ring(s, 0.0, 1.0, lit(fin, 0.5));
    ring(s, 3.4, 1.0, lit(fin, 0.62));
    ring(s, 4.4, 1.0, lit(fin, 1.25).gamma_multiply(0.7));
    for i in 0..4 {
        for side in [-1.0, 1.0] {
            let (x, y) = pipe(i, side);
            let c = v(x, y, z);
            // Воротник, тело трубки и купол с бликом: торец запаян и выпуклый.
            s.disc(c + v(0.3, 1.0, 0.0), X, Y, 5.2, lit(fin, 0.40));
            s.disc(c, X, Y, 4.2, lit(warm, 0.52));
            s.disc(c + v(0.1, -0.3, 0.8), X, Y, 3.4, lit(warm, 0.74));
            s.disc(c + v(0.4, -0.9, 1.4), X, Y, 1.9, lit(warm, 0.96));
        }
    }
    // Тиснение посередине листа.
    s.slot(v(cx, (l.y + h.y) / 2.0, z), Y * 17.0, X, 1.5, lit(fin, 0.48), lit(fin, 1.3));
}

/// Где труба `i` проходит сквозь рёбра.
fn pipe(i: usize, side: f32) -> (f32, f32) {
    ((TOWER.lo.x + TOWER.hi.x) / 2.0 + side * 11.0, TOWER.lo.y + 19.0 + 27.0 * i as f32 + side * 2.6)
}

/// Проволочная скоба, которая держит вентилятор на башне: зацеплена за выемку рёбер, усами уходит в углы рамки.
pub fn clips(s: &mut Draft, front: bool) {
    let mid = (TOWER.lo.x + TOWER.hi.x) / 2.0;
    let x = if front { TOWER.hi.x + 27.0 } else { TOWER.lo.x - 27.0 };
    let y = TOWER.hi.y;
    // Дальний ус не виден: он за рёбрами.
    let p = [v(x, y - 5.0, 158.0), v(if front { mid + 9.0 } else { mid - 9.0 }, y - 1.0, 158.0), v(mid, y - 1.0, 152.0), v(mid, y - 1.0, 60.0)].map(|p| s.at(p));
    s.path(&p, 2.4, |_| VOID.gamma_multiply(0.6));
    s.path(&p, 1.3, |i| lit(FIN, [1.25, 1.25, 1.1, 0.6][i]));
}

/// Водоблок и шланги к радиатору под крышей.
pub fn water_loop(s: &mut Draft) {
    let c = SOCKET;
    s.shadow(v(c.x - 40.0, c.y - 26.0, 8.0), X * 84.0, Y * 84.0, 18.0, 0.7);
    // Радиатор: бачки по краям, между ними плоские трубки с гофрой.
    let b = bx((84.0, 471.0), (0.0, 27.0), (48.0, 170.0));
    s.shadow(v(74.0, 6.0, 0.0), X * 410.0, Y * 40.0, 16.0, 0.6);
    s.block(b, lit(PLASTIC, 1.5), lit(ALU, 0.9));
    // Бачки отделены от сот швом, рамка прикручена к крыше.
    for x in [103.0, 461.0] {
        s.line(v(x, 1.0, 170.0), v(x, 26.0, 170.0), 1.2, VOID.gamma_multiply(0.7));
        s.disc(v(x + if x < 200.0 { 12.0 } else { -12.0 }, 13.5, 170.0), X, Y, 2.6, lit(PLASTIC, 0.6));
    }
    s.sheet(v(118.0, 4.0, 170.0), X * 328.0, Y * 19.0, (8, 2), |p, q| lit(PLASTIC, 1.02 + 0.25 * p + 0.15 * q));
    s.face(&[v(104.0, 27.0, 54.0), v(460.0, 27.0, 54.0), v(460.0, 27.0, 164.0), v(104.0, 27.0, 164.0)], VOID);
    for i in 0..90 {
        let x = 106.0 + 3.95 * i as f32;
        s.line(v(x, 27.0, 55.0), v(x, 27.0, 163.0), 1.0, lit(FIN, 0.36));
    }
    for i in 0..11 {
        let z = 60.0 + 9.8 * i as f32;
        s.line(v(104.0, 27.0, z), v(460.0, 27.0, z), 1.3, lit(PLASTIC, 1.7));
    }
    for i in 0..2 {
        let o = i as f32;
        cable(s, &[v(c.x + 30.0, c.y - 12.0 + 18.0 * o, 44.0), v(c.x + 82.0, c.y - 14.0 + 22.0 * o, 72.0), v(222.0 + 24.0 * o, 84.0 + 14.0 * o, 66.0), v(232.0 + 24.0 * o, 50.0, 40.0), v(232.0 + 24.0 * o, 20.0, 36.0)], 12.5, lit(WIRE, 0.95));
    }
    // Прижимная рамка и корпус помпы.
    s.block(bx((c.x - 42.0, c.x + 42.0), (c.y - 9.0, c.y + 9.0), (14.0, 24.0)), lit(ZINC, 0.45), lit(ZINC, 0.8));
    let ring = |z: f32, r: f32| (0..=40).map(move |i| (i as f32 / 40.0 * std::f32::consts::TAU).sin_cos()).map(move |(a, b)| v(c.x + b * r, c.y + a * r, z));
    let wall: Vec<[(Pos2, Color32); 2]> = ring(16.0, 36.0)
        .zip(ring(57.0, 36.0))
        .map(|(low, top)| {
            let c = lit(PLASTIC, 0.5 + 1.5 * v(low.x - c.x, low.y - c.y, 0.0).unit().dot(LIGHT).max(0.0));
            [(s.at(low), c), (s.at(top), lit(c, 1.3))]
        })
        .collect();
    s.strip(wall.len(), |i| wall[i]);
}

/// Видеокарта: рёбра под стальной пластиной, снизу гранёный кожух, на задней стенке планка. Вентиляторы ставятся в неё снизу.
pub fn card(s: &mut Draft, hot: f32) {
    let (l, h, z) = (CARD.lo, CARD.hi, CARD.hi.z);
    // Карта закрывает плату от света сверху.
    s.shadow(v(-6.0, 214.0, 7.0), X * 330.0, Y * 74.0, 26.0, 0.78);
    let body = Color32::from_rgb(0x3B, 0x47, 0x44);

    // Планка на задней стенке.
    s.sheet(v(1.0, 200.0, 12.0), Z * 126.0, Y * 62.0, (4, 2), |p, q| lit(ZINC, 0.45 + 0.25 * p - 0.1 * q));
    // Низ кожуха, в нём окна вентиляторов.
    s.sheet(v(l.x, h.y, l.z), X * (h.x - l.x), Z * (h.z - l.z), (8, 4), |p, q| lit(body, 0.34 + 0.34 * q + 0.06 * p));
    // Торец к передней стенке.
    s.line(v(h.x - 3.0, h.y, l.z), v(h.x - 3.0, h.y, h.z), 1.0, lit(body, 1.2));

    // За кожухом радиатор: тёмная щель и частые рёбра, у горячей карты они теплее.
    let (top, r) = (211.0, h.x - 6.0);
    let glow = heat_color(hot);
    s.sheet(v(l.x, top, z - 4.0), X * (r - l.x), Y * 44.0, (1, 2), |_, q| VOID.lerp_to_gamma(glow, (0.06 + 0.34 * hot) * (1.0 - q)));
    for i in 0..101 {
        let x = l.x + 3.0 + 3.0 * i as f32;
        let c = lit(FIN, 0.66).lerp_to_gamma(glow, 0.22 * hot);
        let p = [v(x, top, z - 3.0), v(x, 252.0, z - 3.0)].map(|p| s.at(p));
        s.path(&p, 1.1, |i| lit(c, [1.0, 0.45][i]));
    }
    // Тепловая трубка идёт вдоль рёбер.
    s.line(v(18.0, 217.5, z - 2.0), v(r - 6.0, 217.5, z - 2.0), s.mm(v(0.0, 0.0, z), 4.4), lit(VOID, 1.2));
    let p = [v(18.0, 217.2, z - 2.0), v(r - 6.0, 217.2, z - 2.0)].map(|p| s.at(p));
    s.path(&p, s.mm(v(0.0, 0.0, z), 3.2), |_| lit(COPPER, 0.62).lerp_to_gamma(glow, 0.2 * hot));

    // Текстолит и стальная пластина над ним.
    s.line(v(l.x, 209.2, z - 2.0), v(h.x - 24.0, 209.2, z - 2.0), s.mm(v(0.0, 0.0, z), 2.2), lit(PCB, 1.1));
    s.line(v(l.x, 210.6, z - 2.0), v(h.x - 24.0, 210.6, z - 2.0), 1.0, TRACE);
    s.sheet(v(l.x, 202.5, z), X * (h.x - l.x), Y * 4.6, (12, 1), |p, q| lit(ALU, 1.35 - 0.35 * q + 0.45 * (1.0 - (p - 0.62).abs() * 4.0).max(0.0)));
    s.line(v(l.x, 202.5, z), v(h.x, 202.5, z), 1.0, lit(ALU, 1.75));
    s.line(v(l.x, 207.3, z), v(h.x, 207.3, z), 1.0, lit(ALU, 0.4));

    // Кожух: слева глухая панель, на ней показания. Справа косые вырезы, сквозь них видны рёбра.
    let y1 = h.y;
    let piece = |s: &mut Draft, p: &[(f32, f32)], k: [f32; 2]| {
        let (lo, hi) = p.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
        let pts: Vec<Pos2> = p.iter().map(|p| s.at(v(p.0, p.1, z))).collect();
        s.poly(&pts, |i| lit(body, k[0] + (k[1] - k[0]) * (p[i].1 - lo) / (hi - lo)));
    };
    let shade_under = [(l.x, 221.0), (216.0, 221.0), (230.0, 226.0), (r, 226.0)].map(|p| s.at(v(p.0, p.1, z - 1.0)));
    s.path(&shade_under, 5.0, |_| VOID.gamma_multiply(0.5));
    piece(s, &[(l.x, 224.0), (212.0, 224.0), (234.0, y1), (l.x, y1)], [1.12, 0.80]);
    piece(s, &[(l.x, 224.0), (212.0, 224.0), (216.0, 229.0), (l.x, 229.0)], [1.75, 1.45]);
    piece(s, &[(212.0, 249.0), (r + 3.0, 249.0), (h.x - 2.0, 252.0), (h.x - 4.0, y1), (212.0, y1)], [1.05, 0.80]);
    for x in [228.0, 254.0, 280.0] {
        piece(s, &[(x, 224.0), (x + 9.0, 224.0), (x + 21.0, 250.0), (x + 12.0, 250.0)], [1.35, 0.95]);
        s.line(v(x, 224.0, z), v(x + 12.0, 250.0, z), 1.0, lit(body, 2.0));
    }
    piece(s, &[(206.0, 220.0), (r - 2.0, 220.0), (h.x - 2.0, 225.5), (208.0, 225.5)], [1.75, 1.3]);
    piece(s, &[(r - 9.0, 224.0), (h.x - 2.0, 225.0), (h.x - 2.0, 253.0), (r - 1.0, 253.0)], [1.25, 0.85]);
    let crest = [(l.x, 224.0), (207.0, 224.0), (206.0, 220.0), (r - 2.0, 220.0), (h.x - 2.0, 225.5), (h.x - 2.0, 252.0)].map(|p| s.at(v(p.0, p.1, z)));
    s.path(&crest, 1.0, |_| lit(body, 2.5));
    s.line(v(l.x, y1, z), v(h.x - 4.0, y1, z), 1.2, lit(body, 1.7));
    s.block(bx((-1.0, 4.0), (199.0, 262.0), (z - 6.0, z + 2.0)), lit(ZINC, 0.85), lit(ZINC, 1.25));
}

/// Кабель питания видеокарты: из торца к стеклу и дугой за плату.
pub fn card_power(s: &mut Draft) {
    let z = CARD.hi.z;
    s.block(bx((252.0, 279.0), (208.0, 219.0), (z - 4.0, z + 13.0)), lit(PLASTIC, 1.3), lit(ALU, 1.0));
    for i in 0..6 {
        let o = i as f32 * 4.3;
        cable(s, &[v(254.5 + o, 212.5, z + 11.0), v(262.0 + o * 1.05, 214.0, z + 29.0), v(309.0 + o * 1.2, 232.0, z + 16.0), v(329.0 + o * 0.8, 262.0 + o * 0.2, 92.0), v(306.0 + o * 0.5, 276.0 + o * 0.8, 28.0), v(279.0, 262.0 + o * 1.4, 0.0)], 4.5, WIRE);
    }
}

/// Кожух блока питания со стороны стекла.
pub fn shroud(s: &mut Draft) {
    let z = GLASS;
    s.sheet(v(0.0, DECK, z), X * WIDTH, Y * (FLOOR - DECK), (12, 4), |p, q| lit(STEEL, 0.62 + 0.20 * p - 0.20 * q));
    s.sheet(v(0.0, DECK, z), X * WIDTH, Y * 3.0, (12, 1), |p, q| lit(STEEL, 1.35 + 0.4 * p - 0.45 * q));
    s.line(v(0.0, DECK + 3.6, z), v(WIDTH, DECK + 3.6, z), 1.0, VOID.gamma_multiply(0.55));
    // Отсюда блок питания берёт воздух.
    for i in 0..12 {
        s.slot(v(352.0 + 11.0 * i as f32, 390.0, z), Y * 14.0, X, 2.3, VOID, lit(STEEL, 1.3).gamma_multiply(0.8));
    }
}

/// Стекло: тёмный кант по краю и две косые полосы отражения, почти прозрачные.
pub fn glass(s: &mut Draft) {
    let (w, h) = (WIDTH, FLOOR);
    for (x, d, a) in [(318.0, 74.0, 9), (410.0, 22.0, 7)] {
        let c = Color32::from_white_alpha(a);
        let drop = 236.0;
        let p = [v(x, 0.0, GLASS), v(x + d, 0.0, GLASS), v(x + d - drop * 0.62, drop, GLASS), v(x - drop * 0.62, drop, GLASS)].map(|p| s.at(p));
        s.poly(&p, |i| if i < 2 { c } else { Color32::TRANSPARENT });
    }
    let p = [v(0.0, 0.0, GLASS), v(w, 0.0, GLASS), v(w, h, GLASS), v(0.0, h, GLASS), v(0.0, 0.0, GLASS)].map(|p| s.at(p));
    s.path(&p, 3.0, |_| VOID);
}

/// Передняя панель снаружи: шов и щели, сквозь которые корпус дышит.
pub fn shell(s: &mut Draft, body: Color32, ink: Color32) {
    let z = GLASS;
    s.line(v(WIDTH + 8.0, -11.0, z), v(WIDTH + 8.0, 436.0, z), 1.0, body.lerp_to_gamma(ink, 0.45));
    s.line(v(WIDTH + 9.4, -11.0, z), v(WIDTH + 9.4, 436.0, z), 1.0, body.lerp_to_gamma(Color32::WHITE, 0.35));
    for i in 0..44 {
        let y = 13.0 + 9.2 * i as f32;
        s.slot(v(WIDTH + 21.0, y, z), X * 4.6, Y, 1.6, lit(body, 0.36), Color32::TRANSPARENT);
    }
}
