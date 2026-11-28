# Retro Fear (demoengine)

Mini motor de raycasting al estilo Wolfenstein 3D / Doom, escrito en Rust y dibujado
completamente por software: no usa GPU, cada píxel del frame se calcula en la CPU y se
copia a la ventana.

Todo el motor vive en un solo archivo, `src/main.rs` (~1200 líneas), sin assets externos:
el mapa, los sprites, la fuente y el arma están definidos en el código.

## Qué incluye

- Paredes por raycasting (DDA) con un rayo por columna de pantalla.
- Piso y techo con niebla por distancia.
- Física simple del jugador: aceleración, fricción, salto, gravedad y colisiones.
- Pistola hitscan con retroceso, fogonazo, trazadora y marcas de bala en las paredes.
- Linterna montada en la pistola, que se prende y apaga.
- Resolución interna ajustable en caliente, para ganar FPS.
- Menú de inicio con una demo que se juega sola de fondo.
- Menú de pausa con continuar, opciones (resolución y sensibilidad) y salir.
- Enemigos que persiguen al jugador si lo ven, golpean de cerca y reaparecen.
- Botiquines que curan y vuelven a aparecer.
- HUD: minimapa, barra de vida, FPS, contador de bajas, panel de controles y pantalla de muerte.

## Cómo ejecutarlo

Necesitas Rust 1.85 o superior (el proyecto usa la edición 2024).

```sh
cargo run
```

El perfil `dev` está configurado con `opt-level = 3` en `Cargo.toml`, porque el render por
software sin optimizar va demasiado lento incluso para desarrollo. Para la versión final:

```sh
cargo run --release
```

### Dependencias

| Crate        | Versión | Para qué se usa                                    |
|--------------|---------|----------------------------------------------------|
| `winit`      | 0.30    | Ventana, teclado, mouse y bucle de eventos         |
| `softbuffer` | 0.4     | Framebuffer de píxeles `u32` que se presenta en la ventana |

No hay crate de números aleatorios: se usa un xorshift de 32 bits propio (`rand`).

## Controles

| Tecla / acción | Efecto                                             |
|----------------|----------------------------------------------------|
| `W` `A` `S` `D` | Moverse (adelante, izquierda, atrás, derecha)     |
| `Espacio`      | Saltar                                             |
| Mouse          | Girar (solo en horizontal)                         |
| Clic izquierdo | Disparar; mantenerlo dispara en ráfaga             |
| `F`            | Prender / apagar la linterna                       |
| `1` `2` `3` `4` | Resolución: nativa, 1/2, 1/3 o 1/4                |
| `Esc`          | Abre el menú de pausa                              |

Al morir, un clic reinicia la partida (después de 0,8 s de espera). Si la ventana pierde
el foco, el juego se pausa solo.

### Menú de inicio

El juego parte en un menú con el título **RETRO FEAR** y tres opciones:

- **Inicio:** empieza una partida nueva y captura el mouse.
- **Opciones:** el mismo submenú de resolución y sensibilidad que en la pausa.
- **Salir:** cierra el juego.

De fondo se ve una demo: una partida real que juega un bot, sin HUD. Se maneja igual que
el menú de pausa (ver más abajo).

### Menú de pausa

`Esc` congela el juego, suelta el mouse y abre un menú con tres opciones:

- **Continuar:** vuelve al juego y captura el mouse otra vez.
- **Opciones:** abre un submenú con la resolución (nativa, 1/2, 1/3 o 1/4) y la
  sensibilidad del mouse (de 1 a 10; parte en 5).
- **Salir:** abandona la partida y vuelve al menú de inicio (desde ahí se cierra el juego).

El menú se maneja con el mouse (clic sobre un botón) o con el teclado:

| Tecla                 | Efecto                                          |
|-----------------------|-------------------------------------------------|
| `W` `S` o `↑` `↓`     | Cambiar de botón                                |
| `Enter`               | Elegir; en una opción, pasa al valor siguiente  |
| `A` `D` o `←` `→`     | Bajar o subir el valor de una opción            |
| `Esc`                 | Volver un nivel (de opciones a pausa, de pausa al juego) |

Mientras el menú está abierto se sueltan todas las teclas y la simulación no avanza. Si el
sistema no deja capturar el mouse al continuar, un clic en la ventana lo vuelve a intentar.

## Cómo funciona

### Mapa

El mapa es una grilla de 32 × 24 celdas (`MAP`), escrita como texto: `0` es espacio vacío
y los números `1` a `6` son paredes, cada una con su color en `WALL_COLORS` (gris, rojo,
azul, amarillo, verde y violeta). Todo lo que queda fuera de la grilla cuenta como pared.

Las unidades del mundo son celdas: cada pared mide 1 de ancho y 1 de alto.

### Raycasting

Por cada columna de la pantalla se lanza un rayo desde el jugador (`cast`). El rayo avanza
de celda en celda con el algoritmo DDA hasta chocar con una pared y devuelve:

- el tipo de pared,
- la distancia perpendicular al plano de cámara (así no hay efecto ojo de pez),
- si chocó con una cara norte/sur o este/oeste.

Con la distancia se calcula el alto de la franja de pared en pantalla (`alto / distancia`).
Las caras norte/sur se dibujan al 70 % de brillo para que se distingan las esquinas.

El campo de visión depende de la proporción de la ventana: el plano de cámara mide
`ancho / alto / 2`, lo que deja las celdas cuadradas en pantalla. En 16:9 son unos 83° en
horizontal y 53° en vertical.

La distancia de cada columna se guarda en un buffer de profundidad (`depth`), que después
sirve para saber si un sprite o una marca de bala queda tapado por una pared.

### Piso y techo

No tienen textura: cada fila de la pantalla corresponde a una distancia fija, así que se
calcula un color por fila. Al saltar suben los ojos, por lo que el piso se aleja y el techo
se acerca.

### Iluminación y linterna

Cada superficie recibe dos luces:

- **Ambiente:** la niebla por distancia (`fog`, `1 / (1 + d² · 0,03)`) multiplicada por
  `AMBIENT` (0,3). Es la penumbra que se ve con la linterna apagada.
- **Linterna:** un círculo de borde suave centrado en la mira (`Torch`). Dentro del radio
  interior alumbra a pleno brillo y se desvanece hasta el radio exterior. Su intensidad
  cae con la distancia (`torch_beam`, `1,25 / (1 + d² · 0,02)`).

La linterna ilumina paredes, piso, techo, enemigos y botiquines. Solo se calcula por píxel
dentro del círculo; el resto de la pantalla usa el color ambiente ya calculado por fila o
por columna. Parte prendida y se apaga sola al morir.

Las piezas marcadas como "brillantes" (los ojos de los enemigos) ignoran la iluminación,
así que se ven en la oscuridad.

### Resolución ajustable

El mundo se puede dibujar a menor resolución que la ventana y ampliarse después. Las teclas
`1` a `4` eligen el tamaño de cada píxel del mundo: `1` es la resolución nativa, `2` la
mitad en cada eje (un cuarto de los píxeles), `3` un tercio y `4` un cuarto.

Con una escala mayor que 1, el mundo se dibuja en un buffer aparte (`App::frame`) y se
copia a la ventana repitiendo cada píxel, sin suavizar, lo que da un aspecto pixelado. El
HUD siempre se dibuja encima a la resolución de la ventana, así que el texto no pierde
nitidez. La resolución interna se muestra en el panel de estadísticas (`RES`).

Como el costo del render depende casi solo de la cantidad de píxeles, bajar la resolución
es la forma más directa de subir los FPS.

### Demo del menú de inicio

La demo no es un video: es la misma simulación del juego, con un bot (`Bot`) en lugar del
teclado y el mouse.

- Si ve un enemigo vivo a menos de 12 celdas, gira hacia él, dispara cuando lo tiene en la
  mira y mantiene la distancia: retrocede si está a menos de 3 celdas y avanza si está a
  más de 6.
- Si no ve a nadie, pasea. Tres rayos (al frente y a cada lado) miden el espacio libre:
  con una pared cerca gira hacia el lado más despejado, y si no, avanza cargándose hacia
  donde hay más espacio, con un giro suave al azar para variar el recorrido.

Si el bot muere, la demo se reinicia a los 2 s. Al elegir **Inicio** se descarta la demo y
empieza una partida nueva.

### Sprites

Enemigos y botiquines son sprites que siempre miran a la cámara. No son imágenes: cada uno
es una lista de rectángulos de colores (`ENEMY_PARTS`, `MEDKIT_PARTS`), definidos por su
posición horizontal, su altura en el mundo, su color y si brillan.

Se ordenan del más lejano al más cercano y se dibujan columna por columna, comparando con
el buffer de profundidad para que las paredes los tapen.

### Jugador y física

- Velocidad de movimiento: 3,5 celdas/s. En diagonal se normaliza para no ir más rápido.
- En el suelo la velocidad se acerca rápido a la pedida (aceleración y fricción a la vez);
  en el aire casi no hay control y se conserva el impulso.
- Las colisiones se resuelven un eje a la vez, lo que permite deslizarse por las paredes.
  El jugador es un cuadrado de 0,2 celdas de radio.
- El salto alcanza unas 0,37 celdas de altura, con gravedad de 12 celdas/s².
- Los ojos están a 0,5 celdas del piso. No se puede mirar hacia arriba ni hacia abajo.
- Vida máxima: 100. Al recibir daño la pantalla destella en rojo.

### Arma

La pistola es hitscan: el disparo es instantáneo y usa el mismo rayo que el render, por el
centro de la pantalla y a la altura de los ojos.

- Cadencia: un disparo cada 0,2 s.
- Si hay un enemigo en la línea de tiro antes de la pared, recibe el impacto el más cercano.
  Saltando lo suficiente, la bala pasa por encima de los enemigos.
- Si no, queda una marca en la pared: una chispa clara al principio y luego un agujero
  oscuro que dura 12 s. Hay un máximo de 128 marcas.
- Cada disparo produce retroceso, fogonazo y una trazadora hacia la mira.

El arma se dibuja con rectángulos en la esquina inferior derecha, con la linterna montada
al costado.

### Enemigos

Hay 11 enemigos repartidos por el mapa, ninguno en la sala inicial.

- Tienen 3 puntos de vida; cada disparo quita 1.
- Persiguen al jugador a 1,3 celdas/s, pero solo si lo ven (sin pared entre medio).
- A menos de 0,9 celdas se detienen y golpean: el primer golpe tarda 0,4 s y los
  siguientes llegan cada 0,9 s. Cada golpe quita 10 de vida.
- Al morir se aplastan contra el piso y, 4 s después, reaparecen en una celda libre al
  azar a más de 5 celdas del jugador.

### Botiquines

Hay 7 botiquines. Se recogen al pasar a menos de 0,5 celdas, curan 25 de vida y vuelven a
aparecer a los 20 s. Con la vida llena no se gastan. Al tomarlo la pantalla destella en verde.

### HUD

- **Minimapa** (arriba a la izquierda): el mapa visto desde arriba, con el jugador en
  blanco, los enemigos vivos en naranjo y los botiquines disponibles en verde.
- **Estadísticas** (arriba a la derecha): FPS, promediados cada medio segundo, resolución
  interna y bajas.
- **Controles** (abajo a la izquierda).
- **Barra de vida** (abajo al centro): verde, amarilla o roja según la vida que quede.
- **Pantalla de muerte:** la pantalla se tiñe de rojo, el mundo se congela y se muestra el
  total de bajas.

El texto usa una fuente propia de 3 × 5 píxeles (`glyph`) que solo tiene mayúsculas y
números. Todo el HUD se escala con el alto de la ventana.

### Bucle principal

El bucle de eventos es el de `winit`. Cada frame se actualiza la simulación con el tiempo
transcurrido (`dt`) y luego se dibuja:

- El `dt` tiene un tope de 0,05 s, para no atravesar paredes si la ventana se congela.
- Los frames se limitan a unos 120 por segundo para no quemar CPU.
- El mouse se captura en modo `Locked` (Wayland) y, si no está disponible, en `Confined` (X11).

El orden de dibujo es: piso y techo, paredes, marcas de bala, sprites, mira y arma y tintes
de daño o curación (`render_world`); después se amplía a la ventana y, al final, se dibuja
el HUD (`render_hud`).

## Estructura del código

`src/main.rs` está dividido en secciones:

| Sección     | Contenido                                                        |
|-------------|------------------------------------------------------------------|
| mapa        | `MAP`, colores de paredes, piso y techo, `cell`                  |
| jugador     | `Player`, física y colisiones (`free`)                           |
| arma        | `Gun`, disparo hitscan y marcas de bala (`Impact`)               |
| enemigos    | `Enemy`, persecución, ataque y reaparición                       |
| botiquines  | `Medkit` y el generador aleatorio `rand`                         |
| render      | `cast`, `Torch`, `render_world`, `render_hud`, sprites, arma, minimapa, fuente y paneles |
| demo        | `Bot`, el jugador automático del menú de inicio                  |
| menú        | `Menu`, posición de los botones (`menu_item_rect`) y `draw_menu` |
| aplicación  | `App`, entrada, lógica del menú, bucle de eventos y `main`       |

## Cómo modificarlo

Casi todo se ajusta cambiando constantes al principio de cada sección:

- **Mapa:** edita `MAP`. Todas las filas deben medir lo mismo y el borde debe ser pared.
  Si cambias la distribución, revisa las posiciones en `spawn_enemies`, `spawn_medkits`
  y `Player::new`, para que nada aparezca dentro de una pared.
- **Colores:** `WALL_COLORS`, `CEILING` y `FLOOR`.
- **Movimiento:** `MOVE_SPEED`, `SENS_STEP` y `SENS_DEFAULT` (sensibilidad del mouse), `GRAVITY`, `JUMP_SPEED`.
- **Arma:** `FIRE_INTERVAL`, `IMPACT_LIFE`, `MAX_IMPACTS`.
- **Luz:** `AMBIENT` (qué tan oscuro es el mundo sin linterna), `TORCH_POWER`,
  `TORCH_OUTER` y `TORCH_INNER` (brillo y tamaño del haz).
- **Enemigos:** `ENEMY_HP`, `ENEMY_SPEED`, `ENEMY_DAMAGE`, `RESPAWN_TIME`.
- **Botiquines:** `MEDKIT_HEAL`, `MEDKIT_RESPAWN`.

## Limitaciones

- Las paredes son de color plano, sin texturas.
- Todas las paredes tienen la misma altura y el mapa tiene un solo nivel.
- No se puede mirar hacia arriba ni hacia abajo.
- No hay sonido.
- El render usa un solo hilo, así que el rendimiento depende de la resolución (se puede
  bajar con las teclas `1` a `4`).

## Licencia

Copyright © 2026 TronARM98.

El código se publica bajo la [PolyForm Strict License 1.0.0](LICENSE). En resumen:

- Puedes leer el código, compilarlo y usarlo con fines no comerciales (estudio, uso
  personal, proyectos de hobby).
- No puedes distribuirlo, modificarlo ni crear obras derivadas.
- No puedes usarlo con fines comerciales.

Este resumen no reemplaza el texto de la licencia, que es el que vale.
