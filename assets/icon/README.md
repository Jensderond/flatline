# Icon

The face is called Deadpan: the flat line is its eyelids, and it is not impressed by your page.
All drawings use square cells on a 16 × 16 grid, so their edges fall on whole pixels.

| File | For |
|---|---|
| `icon.svg` | Mac icon, 64 px and up |
| `icon-32.svg` | Mac icon at 32 px, which is 16 pt on a Retina screen |
| `favicon.svg` | browser tab |
| `touch-icon.svg` | home screen of a phone or tablet: a full square, the system rounds it |
| `mark.svg` | inside the app, next to the name |
| `Flatline.icon` | optional: layers for the dark, clear and tinted icon looks of macOS 26 and later |
| `Flatline.icns`, `favicon.ico`, `touch-icon.png` | built from the files above |

## Rebuild

```sh
swift assets/icon/build.swift
```

This needs only Apple's command line tools, which Rust on a Mac needs as well. It takes a few seconds.

## Mac app

In the `Cargo.toml` of the app; paths are relative to that file:

```toml
[package.metadata.rune.bundle]
icon = "../../assets/icon/Flatline.icns"
```

The `.icns` has no 16 and 32 px images at 1x on purpose. macOS 27 puts a light grey tile behind those two, whatever
their shape; without them it scales a larger one down, and that looks right.

With only the `.icns`, macOS works out the dark, clear and tinted looks by itself. To use the colors in `Flatline.icon`,
give Rune both. This needs the full Xcode and adds 1.3 MB:

```toml
icon = "../../assets/icon/Flatline.icon"
resources = ["../../assets/icon/Flatline.icns"]  # replaces the smaller one that Xcode makes
```

## Web

Use this order. Chrome then takes the `.ico`, which is sharper than the SVG on a screen without Retina.

```html
<link rel="icon" href="/favicon.ico" sizes="16x16 32x32 48x48">
<link rel="icon" href="/favicon.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="/touch-icon.png">
```

## Mark inside the app

It keeps its tile: on the app's dark ground the pupils would disappear, and the eyes would look like boots.
Draw it 16 pt high next to 14 pt text. 24 pt works on Retina only, because a cell is then 1.5 pt; 32 pt works everywhere.

Rectangles in cells, in drawing order. Multiply by the size divided by 16.

| Part | x | y | width | height | Color |
|---|---|---|---|---|---|
| Tile | 2 | 0 | 12 | 16 | `#5c121e` |
| Tile | 1 | 1 | 14 | 14 | `#5c121e` |
| Tile | 0 | 2 | 16 | 12 | `#5c121e` |
| Left lid | 1 | 4 | 6 | 2 | `#c4283b` |
| Right lid | 9 | 4 | 6 | 2 | `#c4283b` |
| Flat line | 0 | 6 | 16 | 2 | `#ff3b47` |
| Left eye | 1 | 8 | 6 | 3 | `#fbe6e1` |
| Right eye | 9 | 8 | 6 | 3 | `#fbe6e1` |
| Left pupil | 5 | 8 | 2 | 2 | `#1a070a` |
| Right pupil | 13 | 8 | 2 | 2 | `#1a070a` |
