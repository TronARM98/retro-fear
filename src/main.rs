//! Retro Fear: motor de raycasting minimalista estilo Wolfenstein/Doom.
//!
//! Parte en un menú de inicio con una demo jugándose sola de fondo.
//! Controles: WASD para moverse, Espacio para saltar, mouse para girar, clic para disparar, F prende/apaga la
//! linterna, 1-4 cambian la resolución, Esc abre el menú de pausa (continuar, opciones y salir).

use std::collections::HashSet;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

// ---------------------------------------------------------------- mapa

/// 0 = vacío, cualquier otro número = pared con el color `WALL_COLORS[n]`.
const MAP: [&[u8; 32]; 24] = [
    b"11111111111111111111111111111111",
    b"10000000000300000000050000000001",
    b"10000000000300000000050000000001",
    b"10000000000300600060000000000001",
    b"10000000000300000000000000000001",
    b"10000000000000000000050003300001",
    b"10000000000000000000050003000001",
    b"10000044000300000000050000000001",
    b"10000044000300600060050000002001",
    b"10000000000300000000050000000001",
    b"10000000000300000000050000000001",
    b"12222002222222200022222222002221",
    b"10000000005000000000006000000001",
    b"10000000005000000000006000000001",
    b"10000000005000000000000000000001",
    b"10000000005004004004000000000001",
    b"10003300005000000000006000000001",
    b"10003300000000000000006000220001",
    b"10000000000000000000006000220001",
    b"10000000005004004004006000000001",
    b"10000000005000000000000000000001",
    b"10000000005000000000006000000001",
    b"10000000005000000000006000000001",
    b"11111111111111111111111111111111",
];

const WALL_COLORS: [(f32, f32, f32); 7] = [
    (0.0, 0.0, 0.0),       // 0: sin usar
    (0.72, 0.72, 0.76),    // 1: gris
    (0.86, 0.27, 0.25),    // 2: rojo
    (0.25, 0.62, 0.86),    // 3: azul
    (0.93, 0.76, 0.26),    // 4: amarillo
    (0.36, 0.76, 0.42),    // 5: verde
    (0.67, 0.42, 0.86),    // 6: violeta
];

const CEILING: (f32, f32, f32) = (0.16, 0.18, 0.24);
const FLOOR: (f32, f32, f32) = (0.36, 0.33, 0.30);

fn cell(x: i32, y: i32) -> u8 {
    if x < 0 || y < 0 || y >= MAP.len() as i32 || x >= MAP[0].len() as i32 {
        return 1; // fuera del mapa cuenta como pared
    }
    MAP[y as usize][x as usize] - b'0'
}

// ------------------------------------------------------------- jugador

const MOVE_SPEED: f32 = 3.5; // celdas por segundo
const SENS_STEP: f32 = 0.0005; // radianes por unidad de movimiento del mouse, por cada nivel de sensibilidad
const SENS_DEFAULT: i32 = 5;
const SENS_MAX: i32 = 10;
const RADIUS: f32 = 0.2; // "grosor" del jugador para las colisiones

// Física. Las unidades son celdas: una pared mide 1 de alto.
const GRAVITY: f32 = 12.0; // celdas/s² hacia abajo
const JUMP_SPEED: f32 = 3.0; // velocidad vertical al saltar (sube ~0.37 celdas)
const GROUND_ACCEL: f32 = 12.0; // qué tan rápido se alcanza la velocidad pedida en el suelo
const AIR_ACCEL: f32 = 1.5; // en el aire casi no hay control: se conserva el impulso
const EYE_HEIGHT: f32 = 0.5; // altura de los ojos estando de pie
const MAX_HP: i32 = 100;
const HURT_FLASH: f32 = 0.35; // segundos que dura el destello rojo al recibir daño
const RESTART_DELAY: f32 = 0.8; // espera tras morir antes de poder reiniciar con clic
const HEADROOM: f32 = 0.05; // distancia mínima entre los ojos y el techo

struct Player {
    x: f32,
    y: f32,
    /// Altura de los pies sobre el piso (0 = en el suelo).
    z: f32,
    vx: f32,
    vy: f32,
    vz: f32,
    angle: f32,
    hp: i32,
    /// Tiempo restante del destello rojo al recibir daño.
    hurt: f32,
    /// Tiempo restante del destello verde al tomar un botiquín.
    healed: f32,
    /// Segundos que lleva muerto (0 mientras está vivo).
    dead_for: f32,
}

impl Player {
    fn new() -> Self {
        Player { x: 2.5, y: 2.5, z: 0.0, vx: 0.0, vy: 0.0, vz: 0.0, angle: 0.6, hp: MAX_HP, hurt: 0.0, healed: 0.0, dead_for: 0.0 }
    }

    fn alive(&self) -> bool {
        self.hp > 0
    }

    fn damage(&mut self, amount: i32) {
        self.hp = (self.hp - amount).max(0);
        self.hurt = HURT_FLASH;
    }

    fn on_ground(&self) -> bool {
        self.z <= 0.0
    }

    /// Un paso de simulación. `wish_x/wish_y` es la velocidad horizontal pedida por el teclado.
    fn step(&mut self, wish_x: f32, wish_y: f32, jump: bool, dt: f32) {
        // Horizontal: la velocidad se acerca a la pedida. En el suelo esto hace de
        // aceleración y de fricción a la vez; en el aire apenas cambia.
        let accel = if self.on_ground() { GROUND_ACCEL } else { AIR_ACCEL };
        let t = (accel * dt).min(1.0);
        self.vx += (wish_x - self.vx) * t;
        self.vy += (wish_y - self.vy) * t;

        // Colisión con paredes, un eje a la vez para deslizarse a lo largo de ellas.
        // Al chocar se pierde la velocidad en ese eje.
        let nx = self.x + self.vx * dt;
        if free(nx, self.y) {
            self.x = nx;
        } else {
            self.vx = 0.0;
        }
        let ny = self.y + self.vy * dt;
        if free(self.x, ny) {
            self.y = ny;
        } else {
            self.vy = 0.0;
        }

        // Vertical: salto y gravedad.
        if jump && self.on_ground() {
            self.vz = JUMP_SPEED;
        }
        self.vz -= GRAVITY * dt;
        self.z += self.vz * dt;

        // Colisión con el piso y con el techo.
        let max_z = 1.0 - EYE_HEIGHT - HEADROOM;
        if self.z <= 0.0 {
            self.z = 0.0;
            self.vz = 0.0;
        } else if self.z > max_z {
            self.z = max_z;
            self.vz = self.vz.min(0.0);
        }
    }
}

fn free(x: f32, y: f32) -> bool {
    [(-RADIUS, -RADIUS), (RADIUS, -RADIUS), (-RADIUS, RADIUS), (RADIUS, RADIUS)]
        .iter()
        .all(|(ox, oy)| cell((x + ox).floor() as i32, (y + oy).floor() as i32) == 0)
}

// ---------------------------------------------------------------- arma

const FIRE_INTERVAL: f32 = 0.2; // segundos entre disparos (manteniendo el clic dispara en ráfaga)
const FLASH_TIME: f32 = 0.06; // cuánto dura el fogonazo
const IMPACT_LIFE: f32 = 12.0; // segundos que dura una marca en la pared
const MAX_IMPACTS: usize = 128;

/// Marca que deja un disparo en una pared.
struct Impact {
    x: f32,
    y: f32,
    z: f32,
    age: f32,
}

#[derive(Default)]
struct Gun {
    cooldown: f32,
    /// Retroceso: 1 justo al disparar, baja a 0.
    kick: f32,
    flash: f32,
    /// Linterna prendida.
    light: bool,
    impacts: Vec<Impact>,
}

impl Gun {
    /// Devuelve `true` si este paso mató a un enemigo.
    fn step(&mut self, p: &Player, enemies: &mut [Enemy], trigger: bool, dt: f32) -> bool {
        let mut killed = false;
        self.cooldown -= dt;
        self.flash -= dt;
        self.kick = (self.kick - dt * 6.0).max(0.0);
        for i in &mut self.impacts {
            i.age += dt;
        }
        self.impacts.retain(|i| i.age < IMPACT_LIFE);

        if trigger && self.cooldown <= 0.0 {
            self.cooldown = FIRE_INTERVAL;
            self.kick = 1.0;
            self.flash = FLASH_TIME;

            // Disparo instantáneo (hitscan): el mismo rayo que usa el render, por el
            // centro de la pantalla.
            let (dx, dy) = (p.angle.cos(), p.angle.sin());
            let (_, wall_dist, _) = cast(p.x, p.y, dx, dy);
            // No hay mirar arriba/abajo, así que la bala va a la altura de los ojos.
            let bullet_z = EYE_HEIGHT + p.z;

            // ¿Hay un enemigo en la línea de tiro antes de la pared? Se queda con el más cercano.
            let target = enemies
                .iter_mut()
                .filter(|e| e.alive() && bullet_z < ENEMY_HEIGHT)
                .filter_map(|e| {
                    let (rel_x, rel_y) = (e.x - p.x, e.y - p.y);
                    let ahead = rel_x * dx + rel_y * dy;
                    let side = rel_y * dx - rel_x * dy;
                    (ahead > 0.0 && ahead < wall_dist && side.abs() < ENEMY_WIDTH / 2.0).then_some((ahead, e))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));

            if let Some((_, enemy)) = target {
                enemy.hurt = 0.1;
                enemy.hp -= 1;
                if enemy.hp <= 0 {
                    enemy.dead = Some(0.0);
                    killed = true;
                }
            } else {
                // La marca queda un pelo antes de la pared.
                let d = (wall_dist - 0.01).max(0.0);
                if self.impacts.len() >= MAX_IMPACTS {
                    self.impacts.remove(0);
                }
                self.impacts.push(Impact { x: p.x + dx * d, y: p.y + dy * d, z: bullet_z, age: 0.0 });
            }
        }
        killed
    }
}

// ------------------------------------------------------------ enemigos

const ENEMY_WIDTH: f32 = 0.5;
const ENEMY_HEIGHT: f32 = 0.82;
const ENEMY_HP: i32 = 3;
const ENEMY_SPEED: f32 = 1.3; // celdas por segundo
const ENEMY_STOP_DIST: f32 = 0.9; // se quedan a esta distancia del jugador
const ENEMY_DAMAGE: i32 = 10; // vida que quita cada golpe
const ENEMY_ATTACK_INTERVAL: f32 = 0.9; // segundos entre golpes
const ENEMY_WINDUP: f32 = 0.4; // lo que tarda el primer golpe al llegar junto al jugador
const DEATH_ANIM: f32 = 0.25; // segundos que tarda en aplastarse al morir
const RESPAWN_TIME: f32 = 4.0; // segundos muerto antes de reaparecer en otro lado

struct Enemy {
    x: f32,
    y: f32,
    hp: i32,
    /// Tiempo restante del destello blanco al recibir un disparo.
    hurt: f32,
    /// `Some(segundos desde que murió)` o `None` si está vivo.
    dead: Option<f32>,
    /// Tiempo que falta para el próximo golpe.
    attack_cd: f32,
}

impl Enemy {
    fn new(x: f32, y: f32) -> Self {
        Enemy { x, y, hp: ENEMY_HP, hurt: 0.0, dead: None, attack_cd: ENEMY_WINDUP }
    }

    fn alive(&self) -> bool {
        self.dead.is_none()
    }

    /// Devuelve el daño que le hizo al jugador en este paso.
    fn step(&mut self, p: &Player, rng: &mut u32, dt: f32) -> i32 {
        self.hurt -= dt;

        if let Some(t) = &mut self.dead {
            *t += dt;
            if *t >= RESPAWN_TIME {
                // Reaparece en una celda libre al azar, lejos del jugador.
                let x = 1.0 + rand(rng) * (MAP[0].len() - 2) as f32;
                let y = 1.0 + rand(rng) * (MAP.len() - 2) as f32;
                if free(x, y) && (x - p.x).hypot(y - p.y) > 5.0 {
                    *self = Enemy::new(x, y);
                } // si no sirve, se vuelve a intentar en el próximo frame
            }
            return 0;
        }

        let (to_x, to_y) = (p.x - self.x, p.y - self.y);
        let dist = to_x.hypot(to_y);

        // Pegado al jugador: se queda quieto y golpea cada cierto tiempo.
        if dist < ENEMY_STOP_DIST {
            self.attack_cd -= dt;
            if self.attack_cd <= 0.0 {
                self.attack_cd = ENEMY_ATTACK_INTERVAL;
                return ENEMY_DAMAGE;
            }
            return 0;
        }
        self.attack_cd = ENEMY_WINDUP;

        // Persigue al jugador solo si lo ve (sin pared entre medio).
        let (dx, dy) = (to_x / dist, to_y / dist);
        let (_, wall_dist, _) = cast(self.x, self.y, dx, dy);
        if wall_dist < dist {
            return 0;
        }
        let nx = self.x + dx * ENEMY_SPEED * dt;
        if free(nx, self.y) {
            self.x = nx;
        }
        let ny = self.y + dy * ENEMY_SPEED * dt;
        if free(self.x, ny) {
            self.y = ny;
        }
        0
    }
}

/// Posiciones iniciales de los enemigos (ninguno en la sala donde parte el jugador).
fn spawn_enemies() -> Vec<Enemy> {
    [
        (16.5, 5.5), (18.5, 1.5), (26.5, 2.5), (24.5, 8.5), (29.5, 9.5), (4.5, 14.5),
        (7.5, 20.5), (16.5, 17.5), (13.5, 21.5), (27.5, 14.5), (25.5, 21.5),
    ]
    .iter()
    .map(|&(x, y)| Enemy::new(x, y))
    .collect()
}

// ---------------------------------------------------------- botiquines

const MEDKIT_HEAL: i32 = 25;
const MEDKIT_RESPAWN: f32 = 20.0; // segundos hasta que vuelve a aparecer
const MEDKIT_REACH: f32 = 0.5; // distancia a la que se recoge
const MEDKIT_WIDTH: f32 = 0.3;
const HEAL_FLASH: f32 = 0.3; // segundos que dura el destello verde

struct Medkit {
    x: f32,
    y: f32,
    /// Segundos que faltan para que reaparezca (0 o menos = disponible).
    cooldown: f32,
}

impl Medkit {
    fn available(&self) -> bool {
        self.cooldown <= 0.0
    }

    fn step(&mut self, p: &mut Player, dt: f32) {
        self.cooldown -= dt;
        // Con la vida llena no se gasta.
        if self.available() && p.hp < MAX_HP && (self.x - p.x).hypot(self.y - p.y) < MEDKIT_REACH {
            p.hp = (p.hp + MEDKIT_HEAL).min(MAX_HP);
            p.healed = HEAL_FLASH;
            self.cooldown = MEDKIT_RESPAWN;
        }
    }
}

fn spawn_medkits() -> Vec<Medkit> {
    [(9.5, 9.5), (16.5, 9.5), (29.5, 1.5), (2.5, 21.5), (16.5, 13.5), (20.5, 21.5), (29.5, 21.5)]
        .iter()
        .map(|&(x, y)| Medkit { x, y, cooldown: 0.0 })
        .collect()
}

/// Número pseudoaleatorio en [0, 1) (xorshift), para no depender de un crate.
fn rand(state: &mut u32) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    (*state >> 8) as f32 / (1u32 << 24) as f32
}

// -------------------------------------------------------------- render

fn rgb((r, g, b): (f32, f32, f32), shade: f32) -> u32 {
    let c = |v: f32| ((v * shade).clamp(0.0, 1.0) * 255.0) as u32;
    (c(r) << 16) | (c(g) << 8) | c(b)
}

/// Atenuación con la distancia.
fn fog(dist: f32) -> f32 {
    1.0 / (1.0 + dist * dist * 0.03)
}

// Linterna: sin ella el mundo queda en penumbra; prendida alumbra un círculo
// alrededor de la mira que se va apagando con la distancia.
const AMBIENT: f32 = 0.3; // cuánta luz hay sin linterna (1 = todo iluminado)
const TORCH_POWER: f32 = 1.25; // brillo del haz a quemarropa
const TORCH_OUTER: f32 = 0.42; // radio del haz, en altos de pantalla
const TORCH_INNER: f32 = 0.14; // radio del centro a pleno brillo

/// Brillo que aporta el haz a una superficie a distancia `dist`.
fn torch_beam(dist: f32) -> f32 {
    TORCH_POWER / (1.0 + dist * dist * 0.02)
}

/// El haz de la linterna en pantalla: un círculo de borde suave centrado en la mira.
struct Torch {
    on: bool,
    cx: f32,
    cy: f32,
    inner2: f32,
    outer2: f32,
}

impl Torch {
    fn new(w: usize, h: usize, on: bool) -> Self {
        let (inner, outer) = (TORCH_INNER * h as f32, TORCH_OUTER * h as f32);
        Torch { on, cx: w as f32 / 2.0, cy: h as f32 / 2.0, inner2: inner * inner, outer2: outer * outer }
    }

    /// Cuánto del haz llega al píxel `(x, y)`: 1 en el centro, 0 fuera del círculo.
    fn spot(&self, x: usize, y: usize) -> f32 {
        if !self.on {
            return 0.0;
        }
        let (dx, dy) = (x as f32 + 0.5 - self.cx, y as f32 + 0.5 - self.cy);
        let t = ((self.outer2 - dx * dx - dy * dy) / (self.outer2 - self.inner2)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// ¿El haz toca alguna parte de la fila `y`?
    fn hits_row(&self, y: usize) -> bool {
        let dy = y as f32 + 0.5 - self.cy;
        self.on && dy * dy < self.outer2
    }

    /// Color de un píxel: `dark` (ya calculado con la luz ambiente) fuera del haz, y
    /// dentro la luz ambiente más lo que aporte la linterna.
    fn paint(&self, x: usize, y: usize, base: (f32, f32, f32), ambient: f32, beam: f32, dark: u32) -> u32 {
        let s = self.spot(x, y);
        if s > 0.0 { rgb(base, ambient + s * beam) } else { dark }
    }
}

/// Lanza un rayo desde `(px, py)` avanzando de celda en celda (DDA) hasta chocar.
/// Devuelve (tipo de pared, distancia en múltiplos del largo de `(rx, ry)`, si es cara norte/sur).
fn cast(px: f32, py: f32, rx: f32, ry: f32) -> (u8, f32, bool) {
    let (mut mx, mut my) = (px.floor() as i32, py.floor() as i32);
    let (dx, dy) = ((1.0 / rx).abs(), (1.0 / ry).abs());
    let (step_x, mut side_x) = if rx < 0.0 {
        (-1, (px - mx as f32) * dx)
    } else {
        (1, (mx as f32 + 1.0 - px) * dx)
    };
    let (step_y, mut side_y) = if ry < 0.0 {
        (-1, (py - my as f32) * dy)
    } else {
        (1, (my as f32 + 1.0 - py) * dy)
    };

    loop {
        let ns_side = side_y < side_x;
        let dist = if ns_side {
            my += step_y;
            side_y += dy;
            side_y - dy
        } else {
            mx += step_x;
            side_x += dx;
            side_x - dx
        };
        let c = cell(mx, my);
        if c != 0 {
            return (c, dist.max(1e-4), ns_side);
        }
    }
}

/// Dibuja el mundo (todo menos el HUD). `w` x `h` es la resolución interna, que puede
/// ser menor que la de la ventana.
fn render_world(buf: &mut [u32], w: usize, h: usize, p: &Player, gun: &Gun, enemies: &[Enemy], medkits: &[Medkit]) {
    let half = h as f32 / 2.0;

    // Techo y piso: cada fila tiene una distancia fija, así que es un color por fila.
    // Al saltar suben los ojos: el piso queda más lejos y el techo más cerca.
    let eye = EYE_HEIGHT + p.z;
    let torch = Torch::new(w, h, gun.light && p.alive());
    for (y, row) in buf.chunks_exact_mut(w).enumerate() {
        let from_horizon = y as f32 + 0.5 - half;
        let (base, height) = if from_horizon < 0.0 { (CEILING, 1.0 - eye) } else { (FLOOR, eye) };
        let dist = height * h as f32 / from_horizon.abs().max(0.5);
        let (ambient, beam) = (fog(dist) * AMBIENT, torch_beam(dist));
        let dark = rgb(base, ambient);
        if !torch.hits_row(y) {
            row.fill(dark);
            continue;
        }
        for (x, px) in row.iter_mut().enumerate() {
            *px = torch.paint(x, y, base, ambient, beam, dark);
        }
    }

    // Paredes: un rayo por columna. `depth` guarda la distancia de cada una para
    // saber después si una marca de disparo queda tapada por una pared.
    let mut depth = vec![0.0f32; w];
    let (dir_x, dir_y) = (p.angle.cos(), p.angle.sin());
    // El largo del plano de cámara fija el FOV; con aspect/2 las celdas se ven cuadradas.
    let plane_len = w as f32 / h as f32 / 2.0;
    let (plane_x, plane_y) = (-dir_y * plane_len, dir_x * plane_len);

    for x in 0..w {
        let cam = 2.0 * (x as f32 + 0.5) / w as f32 - 1.0;
        let (rx, ry) = (dir_x + plane_x * cam, dir_y + plane_y * cam);

        let (wall, dist, ns_side) = cast(p.x, p.y, rx, ry);
        depth[x] = dist;

        // `dist` es perpendicular al plano de cámara, así no hay efecto ojo de pez.
        let line = h as f32 / dist;
        let top = (half - line * (1.0 - eye)).max(0.0) as usize;
        let bottom = ((half + line * eye) as usize).min(h);

        // Las caras norte/sur van más oscuras para que se noten las esquinas.
        let side = if ns_side { 0.7 } else { 1.0 };
        let base = WALL_COLORS[wall as usize % WALL_COLORS.len()];
        let (ambient, beam) = (fog(dist) * AMBIENT * side, torch_beam(dist) * side);
        let dark = rgb(base, ambient);
        for y in top..bottom {
            buf[y * w + x] = torch.paint(x, y, base, ambient, beam, dark);
        }
    }

    // Marcas de disparo: se proyecta el punto del mundo a la pantalla.
    for i in &gun.impacts {
        let (rel_x, rel_y) = (i.x - p.x, i.y - p.y);
        let d = rel_x * dir_x + rel_y * dir_y; // distancia hacia adelante
        if d < 0.05 {
            continue; // detrás de la cámara
        }
        let side = rel_y * dir_x - rel_x * dir_y; // cuánto a la derecha
        let sx = (side / (d * plane_len) + 1.0) / 2.0 * w as f32;
        let sy = half + (eye - i.z) * h as f32 / d;
        if sx < 0.0 || sx >= w as f32 || d > depth[sx as usize] + 0.05 {
            continue; // fuera de pantalla o tapada
        }
        // Recién hecha es una chispa clara; después queda el agujero oscuro.
        let (size, color) = if i.age < 0.08 { (0.07, 0xffd070) } else { (0.035, 0x0c0c0e) };
        let r = ((size * h as f32 / d) as i32).max(1);
        fill_rect(buf, w, h, sx as i32 - r, sy as i32 - r, r * 2, r * 2, color);
    }

    // Enemigos y botiquines: se dibujan siempre de frente a la cámara, del más lejano
    // al más cercano para que se tapen bien entre ellos.
    enum Sprite<'a> {
        Enemy(&'a Enemy),
        Medkit,
    }
    let project = |x: f32, y: f32| {
        let (rel_x, rel_y) = (x - p.x, y - p.y);
        let d = rel_x * dir_x + rel_y * dir_y; // distancia hacia adelante
        let side = rel_y * dir_x - rel_x * dir_y; // cuánto a la derecha
        (d > 0.1).then_some((d, side))
    };
    let mut sprites: Vec<(f32, f32, Sprite)> = Vec::new();
    sprites.extend(enemies.iter().filter_map(|e| project(e.x, e.y).map(|(d, s)| (d, s, Sprite::Enemy(e)))));
    sprites.extend(
        medkits
            .iter()
            .filter(|m| m.available())
            .filter_map(|m| project(m.x, m.y).map(|(d, s)| (d, s, Sprite::Medkit))),
    );
    sprites.sort_by(|a, b| b.0.total_cmp(&a.0));

    for (d, side, sprite) in sprites {
        let (parts, width, squash, flash): (&[Part], f32, f32, bool) = match sprite {
            Sprite::Medkit => (&MEDKIT_PARTS, MEDKIT_WIDTH, 1.0, false),
            // Al morir el enemigo se aplasta contra el piso y desaparece.
            Sprite::Enemy(e) => match e.dead {
                Some(t) if t >= DEATH_ANIM => continue,
                Some(t) => (&ENEMY_PARTS, ENEMY_WIDTH, 1.0 - t / DEATH_ANIM, false),
                None => (&ENEMY_PARTS, ENEMY_WIDTH, 1.0, e.hurt > 0.0),
            },
        };
        let scale = h as f32 / d; // píxeles por unidad del mundo a esa distancia
        let center = (side / (d * plane_len) + 1.0) / 2.0 * w as f32;
        let (ambient, beam) = (fog(d) * AMBIENT, torch_beam(d));

        for &(u0, u1, z0, z1, color, glows) in parts {
            let x0 = ((center + u0 * width * scale) as i32).clamp(0, w as i32) as usize;
            let x1 = ((center + u1 * width * scale).ceil() as i32).clamp(0, w as i32) as usize;
            let y0 = ((half + (eye - z1 * squash) * scale) as i32).clamp(0, h as i32) as usize;
            let y1 = ((half + (eye - z0 * squash) * scale).ceil() as i32).clamp(0, h as i32) as usize;
            // El destello de daño y las piezas que brillan no dependen de la luz.
            let fixed = if flash {
                Some(0xffffff)
            } else if glows {
                Some(rgb(color, 1.0))
            } else {
                None
            };
            let dark = rgb(color, ambient);
            for x in x0..x1 {
                if d < depth[x] {
                    for y in y0..y1 {
                        buf[y * w + x] = fixed.unwrap_or_else(|| torch.paint(x, y, color, ambient, beam, dark));
                    }
                }
            }
        }
    }

    if p.alive() {
        crosshair(buf, w, h);
        weapon(buf, w, h, gun);
    }
    // Destello rojo al recibir daño; al morir la pantalla queda teñida.
    let red = if p.alive() { (p.hurt / HURT_FLASH).clamp(0.0, 1.0) * 0.45 } else { 0.6 };
    if red > 0.0 {
        tint(buf, 0x8a0f0f, red);
    }
    // Destello verde al tomar un botiquín.
    if p.alive() && p.healed > 0.0 {
        tint(buf, 0x3fae55, (p.healed / HEAL_FLASH).min(1.0) * 0.3);
    }
}

/// Dibuja el HUD encima del mundo, siempre a la resolución de la ventana para que el
/// texto se lea bien. `res` es la resolución interna, solo para mostrarla.
fn render_hud(
    buf: &mut [u32], w: usize, h: usize,
    p: &Player, enemies: &[Enemy], medkits: &[Medkit], kills: u32, fps: u32, res: (usize, usize),
) {
    minimap(buf, w, h, p, enemies, medkits);
    stats_panel(buf, w, h, fps, kills, res);
    controls_panel(buf, w, h);
    if p.alive() {
        health_bar(buf, w, h, p.hp);
    } else {
        game_over(buf, w, h, kills, p.dead_for >= RESTART_DELAY);
    }
}

/// Mezcla toda la pantalla con `color` (`amount` entre 0 y 1).
fn tint(buf: &mut [u32], color: u32, amount: f32) {
    let a = (amount.clamp(0.0, 1.0) * 256.0) as u32;
    let ch = |px: u32, shift: u32| {
        let (from, to) = ((px >> shift) & 0xff, (color >> shift) & 0xff);
        ((from * (256 - a) + to * a) >> 8) << shift
    };
    for px in buf.iter_mut() {
        *px = ch(*px, 16) | ch(*px, 8) | ch(*px, 0);
    }
}

/// Barra de vida abajo al centro.
fn health_bar(buf: &mut [u32], w: usize, h: usize, hp: i32) {
    let s = font_scale(h);
    let pad = s * 2;
    let label = "VIDA";
    let number = format!("{hp:>3}");
    let bar_w = 50 * s;
    let label_w = text_width(label.len() + 1, s) + s;
    let pw = label_w + bar_w + s * 2 + text_width(number.len(), s) + pad * 2;
    let ph = 5 * s + pad * 2;
    let (x0, y0) = ((w as i32 - pw) / 2, h as i32 - ph - pad * 2);
    panel(buf, w, h, x0, y0, pw, ph);

    let color = match hp {
        51.. => 0x5cc26b,
        26..=50 => 0xedc242,
        _ => 0xdb4540,
    };
    draw_text(buf, w, h, x0 + pad, y0 + pad, s, label, 0xffffff);
    let bx = x0 + pad + label_w;
    fill_rect(buf, w, h, bx, y0 + pad, bar_w, 5 * s, 0x30333b);
    fill_rect(buf, w, h, bx, y0 + pad, bar_w * hp.clamp(0, MAX_HP) / MAX_HP, 5 * s, color);
    draw_text(buf, w, h, bx + bar_w + s * 2, y0 + pad, s, &number, color);
}

/// Pantalla de muerte.
fn game_over(buf: &mut [u32], w: usize, h: usize, kills: u32, can_restart: bool) {
    let s = font_scale(h);
    let centered = |buf: &mut [u32], y: i32, scale: i32, text: &str, color: u32| {
        let x = (w as i32 - text_width(text.len(), scale)) / 2;
        draw_text(buf, w, h, x + scale, y + scale, scale, text, 0x000000); // sombra
        draw_text(buf, w, h, x, y, scale, text, color);
    };
    let mid = h as i32 / 2;
    centered(buf, mid - 22 * s, s * 4, "MORISTE", 0xffffff);
    centered(buf, mid + 4 * s, s * 2, &format!("BAJAS {kills}"), 0xf0a030);
    if can_restart {
        centered(buf, mid + 22 * s, s, "CLIC PARA REINICIAR", 0xffffff);
    }
}

/// Pieza rectangular de un sprite: (u0, u1, z0, z1, color, brilla). `u` va en anchos del
/// sprite (0 = centro) y `z` es la altura en el mundo. Las que brillan ignoran la niebla.
type Part = (f32, f32, f32, f32, (f32, f32, f32), bool);

/// Botiquín: caja blanca con una cruz roja.
const MEDKIT_PARTS: [Part; 3] = [
    (-0.50, 0.50, 0.06, 0.32, (0.93, 0.93, 0.90), false),
    (-0.10, 0.10, 0.10, 0.28, (0.86, 0.20, 0.18), false),
    (-0.30, 0.30, 0.16, 0.22, (0.86, 0.20, 0.18), false),
];

/// Las piezas de un enemigo, todas rectángulos planos.
const ENEMY_PARTS: [Part; 6] = [
    (-0.32, -0.06, 0.00, 0.30, (0.30, 0.13, 0.10), false), // pierna izquierda
    (0.06, 0.32, 0.00, 0.30, (0.30, 0.13, 0.10), false),   // pierna derecha
    (-0.50, 0.50, 0.30, 0.62, (0.95, 0.38, 0.14), false),  // cuerpo
    (-0.28, 0.28, 0.62, 0.82, (1.00, 0.55, 0.28), false),  // cabeza
    (-0.20, -0.06, 0.70, 0.76, (1.00, 0.95, 0.40), true),  // ojo izquierdo
    (0.06, 0.20, 0.70, 0.76, (1.00, 0.95, 0.40), true),    // ojo derecho
];

/// Línea gruesa hecha de cuadraditos.
fn line(buf: &mut [u32], w: usize, h: usize, (x0, y0): (f32, f32), (x1, y1): (f32, f32), t: i32, color: u32) {
    let steps = ((x1 - x0).abs().max((y1 - y0).abs()) as i32).max(1);
    for i in 0..=steps {
        let k = i as f32 / steps as f32;
        let (x, y) = (x0 + (x1 - x0) * k, y0 + (y1 - y0) * k);
        fill_rect(buf, w, h, x as i32 - t / 2, y as i32 - t / 2, t, t, color);
    }
}

/// Mira en el centro: cuatro rayitas con un hueco al medio.
fn crosshair(buf: &mut [u32], w: usize, h: usize) {
    let (cx, cy) = (w as i32 / 2, h as i32 / 2);
    let u = (h as i32 / 360).max(1);
    let (gap, len) = (u * 3, u * 5);
    let c = 0xf2f2f2;
    fill_rect(buf, w, h, cx - gap - len, cy - u, len, u * 2, c);
    fill_rect(buf, w, h, cx + gap, cy - u, len, u * 2, c);
    fill_rect(buf, w, h, cx - u, cy - gap - len, u * 2, len, c);
    fill_rect(buf, w, h, cx - u, cy + gap, u * 2, len, c);
}

/// Pistola vista desde atrás, abajo a la derecha, armada con rectángulos.
fn weapon(buf: &mut [u32], w: usize, h: usize, gun: &Gun) {
    let u = h as f32 / 40.0; // unidad de dibujo
    let gx = w as f32 * 0.66;
    // Con el retroceso el arma baja y se va un poco a la derecha.
    let gy = h as f32 + gun.kick * u * 2.5;
    let gx = gx + gun.kick * u * 0.8;
    // Rectángulo en unidades relativas al arma (y negativo = hacia arriba).
    let mut part = |x0: f32, y0: f32, x1: f32, y1: f32, color: u32| {
        fill_rect(
            buf, w, h,
            (gx + x0 * u) as i32,
            (gy + y0 * u) as i32,
            ((x1 - x0) * u).ceil() as i32,
            ((y1 - y0) * u).ceil() as i32,
            color,
        );
    };

    if gun.flash > 0.0 {
        part(-2.2, -18.5, 2.2, -14.0, 0xffb030);
        part(-1.2, -17.5, 1.2, -14.0, 0xfff2c0);
    }
    part(-3.2, -7.5, 3.2, 1.0, 0x23252b); // empuñadura
    part(-2.6, -14.0, 2.6, -6.5, 0x464a55); // corredera
    part(-2.6, -14.0, 2.6, -13.2, 0x6f7482); // brillo de arriba
    part(-2.6, -9.5, 2.6, -9.1, 0x30333b); // ranura
    part(-2.3, -15.0, -1.1, -14.0, 0x17181c); // alza izquierda
    part(1.1, -15.0, 2.3, -14.0, 0x17181c); // alza derecha
    part(-0.4, -14.8, 0.4, -14.0, 0xf0a030); // punto de mira
    part(2.6, -11.5, 4.3, -8.0, 0x17181c); // linterna, montada al costado
    part(2.6, -12.3, 4.5, -11.5, 0x30333b); // cabezal de la linterna
    if gun.light {
        part(2.9, -12.7, 4.2, -12.3, 0xfff2c0); // resplandor del foco
    }

    // Trazadora desde la boca del arma hasta la mira.
    if gun.flash > 0.0 {
        let t = (u / 5.0).max(1.0) as i32;
        line(buf, w, h, (gx, gy - 16.0 * u), (w as f32 / 2.0, h as f32 / 2.0), t, 0xfff2c0);
    }
}

/// Rectángulo relleno, recortado a la pantalla.
fn fill_rect(buf: &mut [u32], w: usize, h: usize, x: i32, y: i32, rw: i32, rh: i32, color: u32) {
    let (x0, x1) = (x.clamp(0, w as i32) as usize, (x + rw).clamp(0, w as i32) as usize);
    let (y0, y1) = (y.clamp(0, h as i32) as usize, (y + rh).clamp(0, h as i32) as usize);
    for row in y0..y1 {
        buf[row * w + x0..row * w + x1].fill(color);
    }
}

/// Vista desde arriba en la esquina superior izquierda.
fn minimap(buf: &mut [u32], w: usize, h: usize, p: &Player, enemies: &[Enemy], medkits: &[Medkit]) {
    // Ocupa más o menos un tercio del alto de la ventana.
    let cs = (h as i32 / 3 / MAP.len() as i32).max(3); // píxeles por celda
    let margin = cs * 2;
    let (cols, rows) = (MAP[0].len() as i32, MAP.len() as i32);

    // Borde
    fill_rect(buf, w, h, margin - 2, margin - 2, cols * cs + 4, rows * cs + 4, 0x000000);

    for my in 0..rows {
        for mx in 0..cols {
            let c = cell(mx, my);
            let color = if c == 0 {
                0x14161c
            } else {
                rgb(WALL_COLORS[c as usize % WALL_COLORS.len()], 0.85)
            };
            fill_rect(buf, w, h, margin + mx * cs, margin + my * cs, cs, cs, color);
        }
    }

    // Botiquines disponibles: puntos verdes. Enemigos vivos: puntos naranjos.
    let dot = (cs / 2).max(3);
    for m in medkits.iter().filter(|m| m.available()) {
        let (mx, my) = (margin as f32 + m.x * cs as f32, margin as f32 + m.y * cs as f32);
        fill_rect(buf, w, h, mx as i32 - dot / 2, my as i32 - dot / 2, dot, dot, 0x6ee07f);
    }
    for e in enemies.iter().filter(|e| e.alive()) {
        let (ex, ey) = (margin as f32 + e.x * cs as f32, margin as f32 + e.y * cs as f32);
        fill_rect(buf, w, h, ex as i32 - dot / 2, ey as i32 - dot / 2, dot, dot, 0xf26024);
    }

    // Jugador: una línea hacia donde mira y un punto encima.
    let px = margin as f32 + p.x * cs as f32;
    let py = margin as f32 + p.y * cs as f32;
    let (dx, dy) = (p.angle.cos(), p.angle.sin());
    for i in 0..(cs * 2) {
        let (lx, ly) = (px + dx * i as f32, py + dy * i as f32);
        fill_rect(buf, w, h, lx as i32 - 1, ly as i32 - 1, 2, 2, 0xffffff);
    }
    fill_rect(buf, w, h, px as i32 - dot / 2, py as i32 - dot / 2, dot, dot, 0xffffff);
}

/// Fuente de 3x5 píxeles: cada fila es un número de 3 bits.
fn glyph(c: char) -> [u8; 5] {
    match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b001, 0b001],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        '/' => [0b001, 0b001, 0b010, 0b100, 0b100],
        'A' => [0b010, 0b101, 0b111, 0b101, 0b101],
        'B' => [0b110, 0b101, 0b110, 0b101, 0b110],
        'C' => [0b011, 0b100, 0b100, 0b100, 0b011],
        'D' => [0b110, 0b101, 0b101, 0b101, 0b110],
        'E' => [0b111, 0b100, 0b110, 0b100, 0b111],
        'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'G' => [0b011, 0b100, 0b101, 0b101, 0b011],
        'H' => [0b101, 0b101, 0b111, 0b101, 0b101],
        'I' => [0b111, 0b010, 0b010, 0b010, 0b111],
        'J' => [0b001, 0b001, 0b001, 0b101, 0b010],
        'K' => [0b101, 0b101, 0b110, 0b101, 0b101],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'M' => [0b101, 0b111, 0b111, 0b101, 0b101],
        'N' => [0b111, 0b101, 0b101, 0b101, 0b101],
        'O' => [0b010, 0b101, 0b101, 0b101, 0b010],
        'P' => [0b110, 0b101, 0b110, 0b100, 0b100],
        'Q' => [0b010, 0b101, 0b101, 0b111, 0b011],
        'R' => [0b110, 0b101, 0b110, 0b101, 0b101],
        'S' => [0b011, 0b100, 0b010, 0b001, 0b110],
        'T' => [0b111, 0b010, 0b010, 0b010, 0b010],
        'U' => [0b101, 0b101, 0b101, 0b101, 0b111],
        'V' => [0b101, 0b101, 0b101, 0b101, 0b010],
        'W' => [0b101, 0b101, 0b111, 0b111, 0b101],
        'X' => [0b101, 0b101, 0b010, 0b101, 0b101],
        'Y' => [0b101, 0b101, 0b010, 0b010, 0b010],
        'Z' => [0b111, 0b001, 0b010, 0b100, 0b111],
        _ => [0; 5], // espacio y todo lo demás
    }
}

/// Tamaño de cada "píxel" de la fuente según el alto de la ventana.
fn font_scale(h: usize) -> i32 {
    (h as i32 / 240).max(2)
}

/// Ancho en píxeles de un texto de `chars` caracteres (3 de ancho + 1 de separación).
fn text_width(chars: usize, s: i32) -> i32 {
    chars as i32 * 4 * s - s
}

/// Dibuja texto (solo mayúsculas y números) con la esquina superior izquierda en `(x, y)`.
fn draw_text(buf: &mut [u32], w: usize, h: usize, x: i32, y: i32, s: i32, text: &str, color: u32) {
    for (i, ch) in text.chars().enumerate() {
        let gx = x + i as i32 * 4 * s;
        for (row, bits) in glyph(ch).iter().enumerate() {
            for col in 0..3 {
                if bits & (0b100 >> col) != 0 {
                    fill_rect(buf, w, h, gx + col * s, y + row as i32 * s, s, s, color);
                }
            }
        }
    }
}

/// Fondo oscuro con borde para los paneles de texto.
fn panel(buf: &mut [u32], w: usize, h: usize, x: i32, y: i32, pw: i32, ph: i32) {
    fill_rect(buf, w, h, x - 2, y - 2, pw + 4, ph + 4, 0x000000);
    fill_rect(buf, w, h, x, y, pw, ph, 0x14161c);
}

/// Panel con los FPS, la resolución interna y las bajas en la esquina superior derecha.
fn stats_panel(buf: &mut [u32], w: usize, h: usize, fps: u32, kills: u32, (res_w, res_h): (usize, usize)) {
    let lines = [
        (format!("FPS {fps}"), 0xffffff),
        (format!("RES {res_w}X{res_h}"), 0xffffff),
        (format!("BAJAS {kills}"), 0xf0a030),
    ];
    let s = font_scale(h);
    let pad = s * 2;
    let line_h = 8 * s;
    let chars = lines.iter().map(|(t, _)| t.len()).max().unwrap_or(0);
    let pw = text_width(chars, s) + pad * 2;
    let ph = lines.len() as i32 * line_h - 3 * s + pad * 2;
    let (x0, y0) = (w as i32 - pw - pad * 2, pad * 2);
    panel(buf, w, h, x0, y0, pw, ph);
    for (i, (text, color)) in lines.iter().enumerate() {
        draw_text(buf, w, h, x0 + pad, y0 + pad + i as i32 * line_h, s, text, *color);
    }
}

const CONTROLS: [(&str, &str); 7] = [
    ("WASD", "MOVER"),
    ("ESPACIO", "SALTAR"),
    ("MOUSE", "GIRAR"),
    ("CLIC", "DISPARAR"),
    ("F", "LINTERNA"),
    ("1234", "RESOLUCION"),
    ("ESC", "PAUSA"),
];

/// Panel con los controles en la esquina inferior izquierda.
fn controls_panel(buf: &mut [u32], w: usize, h: usize) {
    let s = font_scale(h);
    let pad = s * 2;
    let line_h = 8 * s;
    let key_chars = CONTROLS.iter().map(|(k, _)| k.len()).max().unwrap_or(0);
    let action_chars = CONTROLS.iter().map(|(_, a)| a.len()).max().unwrap_or(0);
    let action_x = text_width(key_chars + 2, s) + s; // columna donde empiezan las acciones

    let pw = action_x + text_width(action_chars, s) + pad * 2;
    let ph = CONTROLS.len() as i32 * line_h - 3 * s + pad * 2;
    let (x0, y0) = (pad * 2, h as i32 - ph - pad * 2);
    panel(buf, w, h, x0, y0, pw, ph);

    for (i, (key, action)) in CONTROLS.iter().enumerate() {
        let y = y0 + pad + i as i32 * line_h;
        draw_text(buf, w, h, x0 + pad, y, s, key, 0xf0a030);
        draw_text(buf, w, h, x0 + pad + action_x, y, s, action, 0xffffff);
    }
}

// ---------------------------------------------------------------- demo

const BOT_TURN: f32 = 3.0; // radianes por segundo que gira el bot
const BOT_SIGHT: f32 = 12.0; // hasta qué distancia ve enemigos
const DEMO_RESTART: f32 = 2.0; // segundos que la demo queda en la pantalla de muerte

/// Lo que "aprieta" el bot que juega la demo del menú de inicio.
struct BotInput {
    forward: f32,
    /// Giro de este frame, en radianes.
    turn: f32,
    fire: bool,
}

#[derive(Default)]
struct Bot {
    /// Hacia dónde está girando para esquivar una pared (0 = no está esquivando).
    dodge: f32,
    /// Giro suave al azar mientras pasea, para no ir siempre en línea recta.
    drift: f32,
    /// Segundos que faltan para elegir otro `drift`.
    drift_for: f32,
}

impl Bot {
    /// Si ve un enemigo le apunta y dispara manteniendo la distancia; si no, pasea
    /// esquivando paredes.
    fn step(&mut self, p: &Player, enemies: &[Enemy], rng: &mut u32, dt: f32) -> BotInput {
        // El enemigo vivo más cercano que esté a la vista (sin pared entre medio).
        let target = enemies
            .iter()
            .filter(|e| e.alive())
            .filter_map(|e| {
                let (to_x, to_y) = (e.x - p.x, e.y - p.y);
                let dist = to_x.hypot(to_y);
                if dist < 0.01 || dist > BOT_SIGHT {
                    return None;
                }
                let (_, wall_dist, _) = cast(p.x, p.y, to_x / dist, to_y / dist);
                (wall_dist > dist).then_some((dist, to_y.atan2(to_x)))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));

        if let Some((dist, angle)) = target {
            use std::f32::consts::{PI, TAU};
            let diff = (angle - p.angle + PI).rem_euclid(TAU) - PI; // camino más corto
            self.dodge = 0.0;
            return BotInput {
                forward: if dist < 3.0 { -1.0 } else if dist > 6.0 { 1.0 } else { 0.0 },
                turn: diff.clamp(-BOT_TURN * dt, BOT_TURN * dt),
                fire: diff.abs() < 0.06,
            };
        }

        // Sin enemigos a la vista: tres "bigotes" miden cuánto espacio hay al frente
        // y a cada lado.
        let look = |a: f32| cast(p.x, p.y, (p.angle + a).cos(), (p.angle + a).sin()).1;
        let (front, left, right) = (look(0.0), look(-0.7), look(0.7));
        self.drift_for -= dt;
        if self.drift_for <= 0.0 {
            self.drift_for = 1.5 + rand(rng) * 3.0;
            self.drift = (rand(rng) - 0.5) * 1.2;
        }
        if front < 1.5 {
            // Pared al frente: gira hacia el lado más despejado hasta que se abra el
            // camino, sin cambiar de lado a medio giro.
            if self.dodge == 0.0 {
                self.dodge = if right > left { 1.0 } else { -1.0 };
            }
            BotInput { forward: if front < 0.6 { 0.0 } else { 0.5 }, turn: self.dodge * BOT_TURN * dt, fire: false }
        } else {
            self.dodge = 0.0;
            // Se va cargando hacia donde hay más espacio para no ir pegado a las paredes.
            let steer = self.drift + (right - left).clamp(-1.0, 1.0) * 0.8;
            BotInput { forward: 1.0, turn: steer * dt, fire: false }
        }
    }
}

// ---------------------------------------------------------------- menú

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    /// Menú de inicio, con la demo de fondo.
    Main,
    Pause,
    Options,
}

const GAME_TITLE: &str = "RETRO FEAR";

const MENU_ITEMS: usize = 3; // los dos menús tienen tres opciones
const MENU_CHARS: usize = 22; // ancho de los botones, en caracteres
const MAX_SCALE: usize = 4;
const RES_LABELS: [&str; MAX_SCALE] = ["NATIVA", "1/2", "1/3", "1/4"];

/// Rectángulo `(x, y, ancho, alto)` del botón `i`. Lo usan el dibujo y el mouse, así
/// siempre coinciden.
fn menu_item_rect(w: usize, h: usize, i: usize) -> (i32, i32, i32, i32) {
    let ts = font_scale(h) * 2;
    let pad = ts * 2;
    let (iw, ih, gap) = (text_width(MENU_CHARS, ts) + pad * 2, 5 * ts + pad * 2, ts);
    let n = MENU_ITEMS as i32;
    let top = (h as i32 - (n * ih + (n - 1) * gap)) / 2 + 6 * ts;
    ((w as i32 - iw) / 2, top + i as i32 * (ih + gap), iw, ih)
}

/// Oscurece el juego y dibuja encima el título y los botones, con el elegido resaltado.
/// Con `big` (menú de inicio) el título va más grande y en rojo, y el fondo se oscurece
/// menos para que se vea la demo.
fn draw_menu(buf: &mut [u32], w: usize, h: usize, title: &str, items: &[String], selected: usize, big: bool) {
    tint(buf, 0x000000, if big { 0.4 } else { 0.6 });
    let ts = font_scale(h) * 2;
    let centered = |text: &str, scale: i32| (w as i32 - text_width(text.len(), scale)) / 2;

    // El título grande se achica si no cabe en una ventana angosta.
    let (title_s, title_color) = if big {
        ((ts * 3).min(w as i32 * 9 / 10 / (title.len() as i32 * 4)).max(ts), 0xdb4540)
    } else {
        (ts * 2, 0xffffff)
    };
    let title_y = menu_item_rect(w, h, 0).1 - 4 * ts - 5 * title_s;
    let title_x = centered(title, title_s);
    let shadow = (title_s / 2).max(1);
    draw_text(buf, w, h, title_x + shadow, title_y + shadow, title_s, title, 0x000000);
    draw_text(buf, w, h, title_x, title_y, title_s, title, title_color);

    for (i, text) in items.iter().enumerate() {
        let (x, y, iw, ih) = menu_item_rect(w, h, i);
        panel(buf, w, h, x, y, iw, ih);
        let color = if i == selected {
            fill_rect(buf, w, h, x, y, iw, ih, 0x30333b);
            0xf0a030
        } else {
            0xffffff
        };
        draw_text(buf, w, h, centered(text, ts), y + ts * 2, ts, text, color);
    }
}

// ---------------------------------------------------------- aplicación

struct Gfx {
    window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
}

struct App {
    gfx: Option<Gfx>,
    player: Player,
    keys: HashSet<KeyCode>,
    grabbed: bool,
    gun: Gun,
    enemies: Vec<Enemy>,
    medkits: Vec<Medkit>,
    kills: u32,
    rng: u32,
    /// Clic izquierdo apretado (con el mouse capturado).
    trigger: bool,
    /// Tamaño de cada píxel del mundo en píxeles de ventana: 1 = resolución nativa,
    /// 2 = la mitad, etc. Menos resolución = más FPS.
    scale: usize,
    /// Frame a resolución interna, que después se amplía a la ventana.
    frame: Vec<u32>,
    /// Menú abierto, si hay alguno. Mientras esté abierto el juego queda en pausa.
    menu: Option<Menu>,
    /// Todavía no se empieza a jugar: de fondo corre la demo, manejada por `bot`.
    title: bool,
    bot: Bot,
    /// Botón elegido del menú.
    menu_sel: usize,
    /// Sensibilidad del mouse, de 1 a `SENS_MAX`.
    sens: i32,
    /// Última posición del cursor en la ventana, para el menú.
    cursor: (i32, i32),
    last_frame: Instant,
    // Contador de FPS: se promedia cada medio segundo para que el número no baile.
    fps: u32,
    fps_frames: u32,
    fps_since: Instant,
}

impl App {
    fn set_grab(&mut self, grab: bool) {
        let Some(gfx) = &self.gfx else { return };
        let w = &gfx.window;
        if grab {
            // Locked es lo ideal (Wayland); en X11 se cae a Confined.
            let ok = w.set_cursor_grab(CursorGrabMode::Locked).is_ok()
                || w.set_cursor_grab(CursorGrabMode::Confined).is_ok();
            if !ok {
                return;
            }
        } else {
            let _ = w.set_cursor_grab(CursorGrabMode::None);
        }
        w.set_cursor_visible(!grab);
        self.grabbed = grab;
    }

    /// Pausa el juego y abre el menú (si ya hay uno abierto lo deja como está).
    fn open_menu(&mut self) {
        self.keys.clear();
        self.trigger = false;
        self.set_grab(false);
        if self.menu.is_none() {
            self.menu = Some(Menu::Pause);
            self.menu_sel = 0;
        }
    }

    fn resume(&mut self) {
        self.menu = None;
        self.set_grab(true);
    }

    /// Título y textos de los botones del menú abierto.
    fn menu_items(&self) -> Option<(&'static str, Vec<String>)> {
        Some(match self.menu? {
            Menu::Main => (GAME_TITLE, vec!["INICIO".into(), "OPCIONES".into(), "SALIR".into()]),
            Menu::Pause => ("PAUSA", vec!["CONTINUAR".into(), "OPCIONES".into(), "SALIR".into()]),
            Menu::Options => (
                "OPCIONES",
                vec![
                    format!("RESOLUCION {}", RES_LABELS[self.scale - 1]),
                    format!("SENSIBILIDAD {}", self.sens),
                    "VOLVER".into(),
                ],
            ),
        })
    }

    /// Botón del menú que está bajo el cursor.
    fn hovered(&self) -> Option<usize> {
        self.menu?;
        let size = self.gfx.as_ref()?.window.inner_size();
        let (cx, cy) = self.cursor;
        (0..MENU_ITEMS).find(|&i| {
            let (x, y, iw, ih) = menu_item_rect(size.width as usize, size.height as usize, i);
            (x..x + iw).contains(&cx) && (y..y + ih).contains(&cy)
        })
    }

    /// Enter o clic sobre el botón elegido. En las opciones, avanza al valor siguiente
    /// y vuelve al primero después del último.
    fn menu_activate(&mut self, event_loop: &ActiveEventLoop) {
        match (self.menu, self.menu_sel) {
            (Some(Menu::Main), 0) => {
                // Se acaba la demo y empieza una partida nueva.
                self.title = false;
                self.restart();
                self.resume();
            }
            (Some(Menu::Pause), 0) => self.resume(),
            (Some(Menu::Main | Menu::Pause), 1) => (self.menu, self.menu_sel) = (Some(Menu::Options), 0),
            (Some(Menu::Main), _) => event_loop.exit(),
            (Some(Menu::Pause), _) => {
                // Salir de la partida: se pierde y vuelve el menú de inicio con la demo.
                self.title = true;
                self.restart();
                (self.menu, self.menu_sel) = (Some(Menu::Main), 0);
            }
            (Some(Menu::Options), 0) => self.scale = self.scale % MAX_SCALE + 1,
            (Some(Menu::Options), 1) => self.sens = self.sens % SENS_MAX + 1,
            (Some(Menu::Options), _) => self.menu_back(),
            (None, _) => {}
        }
    }

    /// Sale de las opciones hacia el menú desde el que se entró.
    fn menu_back(&mut self) {
        let parent = if self.title { Menu::Main } else { Menu::Pause };
        (self.menu, self.menu_sel) = (Some(parent), 1);
    }

    /// Izquierda/derecha sobre una opción: baja o sube su valor, sin dar la vuelta.
    fn menu_adjust(&mut self, delta: i32) {
        match (self.menu, self.menu_sel) {
            (Some(Menu::Options), 0) => {
                self.scale = (self.scale as i32 + delta).clamp(1, MAX_SCALE as i32) as usize;
            }
            (Some(Menu::Options), 1) => self.sens = (self.sens + delta).clamp(1, SENS_MAX),
            _ => {}
        }
    }

    fn menu_key(&mut self, code: KeyCode, repeat: bool, event_loop: &ActiveEventLoop) {
        match code {
            KeyCode::ArrowUp | KeyCode::KeyW => self.menu_sel = (self.menu_sel + MENU_ITEMS - 1) % MENU_ITEMS,
            KeyCode::ArrowDown | KeyCode::KeyS => self.menu_sel = (self.menu_sel + 1) % MENU_ITEMS,
            KeyCode::ArrowLeft | KeyCode::KeyA => self.menu_adjust(-1),
            KeyCode::ArrowRight | KeyCode::KeyD => self.menu_adjust(1),
            KeyCode::Enter | KeyCode::NumpadEnter if !repeat => self.menu_activate(event_loop),
            // Esc vuelve un nivel: de opciones al menú anterior, y de pausa al juego.
            KeyCode::Escape if !repeat => match self.menu {
                Some(Menu::Options) => self.menu_back(),
                Some(Menu::Pause) => self.resume(),
                _ => {}
            },
            _ => {}
        }
    }

    fn restart(&mut self) {
        self.player = Player::new();
        self.gun = Gun { light: self.gun.light, ..Gun::default() };
        self.enemies = spawn_enemies();
        self.medkits = spawn_medkits();
        self.kills = 0;
        self.trigger = false;
    }

    fn update(&mut self, dt: f32) {
        if self.menu.is_some() && !self.title {
            return; // en pausa
        }
        self.player.hurt -= dt;
        self.player.healed -= dt;
        if !self.player.alive() {
            // Muerto: el mundo se congela hasta reiniciar. La demo se reinicia sola.
            self.player.dead_for += dt;
            if self.title && self.player.dead_for >= DEMO_RESTART {
                self.restart();
            }
            return;
        }
        // En la demo juega el bot; si no, mandan el teclado y el mouse.
        let (forward, strafe, jump, fire) = if self.title {
            let input = self.bot.step(&self.player, &self.enemies, &mut self.rng, dt);
            self.player.angle += input.turn;
            (input.forward, 0.0, false, input.fire)
        } else {
            let held = |k| self.keys.contains(&k) as i32 as f32;
            (
                held(KeyCode::KeyW) - held(KeyCode::KeyS),
                held(KeyCode::KeyD) - held(KeyCode::KeyA),
                self.keys.contains(&KeyCode::Space),
                self.trigger && self.grabbed,
            )
        };
        let len = (forward * forward + strafe * strafe).sqrt();
        // Normalizado para que en diagonal no se vaya más rápido.
        let k = if len > 0.0 { MOVE_SPEED / len } else { 0.0 };
        let (c, s) = (self.player.angle.cos(), self.player.angle.sin());
        self.player.step(
            (c * forward - s * strafe) * k,
            (s * forward + c * strafe) * k,
            jump,
            dt,
        );
        if self.gun.step(&self.player, &mut self.enemies, fire, dt) {
            self.kills += 1;
        }
        for e in &mut self.enemies {
            let damage = e.step(&self.player, &mut self.rng, dt);
            if damage > 0 {
                self.player.damage(damage);
            }
        }
        for m in &mut self.medkits {
            m.step(&mut self.player, dt);
        }
    }

    fn draw(&mut self) {
        let menu = self.menu_items();
        let Some(gfx) = &mut self.gfx else { return };
        let size = gfx.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return; // minimizada
        };
        gfx.surface.resize(w, h).expect("no se pudo redimensionar");
        let mut buf = gfx.surface.buffer_mut().expect("no hay framebuffer");
        let (w, h) = (w.get() as usize, h.get() as usize);
        let scale = self.scale;
        // Resolución interna, redondeada hacia arriba para cubrir toda la ventana.
        let (lw, lh) = (w.div_ceil(scale), h.div_ceil(scale));
        if scale == 1 {
            render_world(&mut buf, w, h, &self.player, &self.gun, &self.enemies, &self.medkits);
        } else {
            self.frame.resize(lw * lh, 0);
            render_world(&mut self.frame, lw, lh, &self.player, &self.gun, &self.enemies, &self.medkits);
            // Ampliación sin suavizar: cada píxel interno se repite `scale` veces.
            for (y, row) in buf.chunks_exact_mut(w).enumerate() {
                let src = &self.frame[(y / scale) * lw..][..lw];
                for (out, &px) in row.chunks_mut(scale).zip(src) {
                    out.fill(px);
                }
            }
        }
        // La demo del menú de inicio se muestra sin HUD.
        if !self.title {
            render_hud(&mut buf, w, h, &self.player, &self.enemies, &self.medkits, self.kills, self.fps, (lw, lh));
        }
        if let Some((title, items)) = &menu {
            draw_menu(&mut buf, w, h, title, items, self.menu_sel, self.menu == Some(Menu::Main));
        }
        gfx.window.pre_present_notify();
        buf.present().expect("no se pudo presentar el frame");
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let attrs = Window::default_attributes().with_title("Retro Fear");
        let window = Rc::new(event_loop.create_window(attrs).expect("no se pudo crear la ventana"));
        let context = Context::new(window.clone()).expect("no hay contexto gráfico");
        let surface = Surface::new(&context, window.clone()).expect("no hay superficie");
        self.gfx = Some(Gfx { window, surface });
        self.last_frame = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Focused(false) => self.open_menu(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x as i32, position.y as i32);
                if let Some(i) = self.hovered() {
                    self.menu_sel = i;
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                // El primer clic solo captura el mouse; con el mouse capturado, dispara
                // (o reinicia la partida si el jugador está muerto).
                if state == ElementState::Released {
                    self.trigger = false;
                } else if self.menu.is_some() {
                    if let Some(i) = self.hovered() {
                        self.menu_sel = i;
                        self.menu_activate(event_loop);
                    }
                } else if !self.grabbed {
                    self.set_grab(true);
                } else if self.player.alive() {
                    self.trigger = true;
                } else if self.player.dead_for >= RESTART_DELAY {
                    self.restart();
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else { return };
                if self.menu.is_some() {
                    if event.state == ElementState::Pressed {
                        self.menu_key(code, event.repeat, event_loop);
                    }
                    return;
                }
                match event.state {
                    ElementState::Pressed if code == KeyCode::Escape && !event.repeat => self.open_menu(),
                    ElementState::Pressed
                        if matches!(code, KeyCode::Digit1 | KeyCode::Digit2 | KeyCode::Digit3 | KeyCode::Digit4) =>
                    {
                        self.scale = match code {
                            KeyCode::Digit1 => 1,
                            KeyCode::Digit2 => 2,
                            KeyCode::Digit3 => 3,
                            _ => 4,
                        };
                    }
                    ElementState::Pressed if code == KeyCode::KeyF && !event.repeat => {
                        self.gun.light = !self.gun.light;
                    }
                    ElementState::Pressed => {
                        self.keys.insert(code);
                    }
                    ElementState::Released => {
                        self.keys.remove(&code);
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                // Tope al dt para no atravesar paredes si la ventana se congela un rato.
                let dt = (now - self.last_frame).as_secs_f32().min(0.05);
                self.last_frame = now;

                self.fps_frames += 1;
                let elapsed = (now - self.fps_since).as_secs_f32();
                if elapsed >= 0.5 {
                    self.fps = (self.fps_frames as f32 / elapsed).round() as u32;
                    self.fps_frames = 0;
                    self.fps_since = now;
                }
                self.update(dt);
                self.draw();
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (dx, _) } = event {
            if self.grabbed {
                self.player.angle += dx as f32 * self.sens as f32 * SENS_STEP;
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // ~120 fps como máximo para no quemar CPU.
        let next = self.last_frame + Duration::from_micros(8_333);
        if Instant::now() >= next {
            if let Some(gfx) = &self.gfx {
                gfx.window.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::Wait);
        } else {
            event_loop.set_control_flow(ControlFlow::WaitUntil(next));
        }
    }
}

fn main() {
    let event_loop = EventLoop::new().expect("no se pudo crear el event loop");
    let mut app = App {
        gfx: None,
        player: Player::new(),
        keys: HashSet::new(),
        grabbed: false,
        gun: Gun { light: true, ..Gun::default() },
        enemies: spawn_enemies(),
        medkits: spawn_medkits(),
        kills: 0,
        rng: 0x9e3779b9,
        trigger: false,
        scale: 1,
        frame: Vec::new(),
        menu: Some(Menu::Main),
        title: true,
        bot: Bot::default(),
        menu_sel: 0,
        sens: SENS_DEFAULT,
        cursor: (0, 0),
        last_frame: Instant::now(),
        fps: 0,
        fps_frames: 0,
        fps_since: Instant::now(),
    };
    event_loop.run_app(&mut app).expect("error en el event loop");
}
