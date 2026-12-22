# Corne v3 na RMK (nRF52840 / nice!nano v2)

| Połówka | Plik | Rola |
|---|---|---|
| lewa | `corne-rmk-central.uf2` | USB i Bluetooth do komputera |
| prawa | `corne-rmk-peripheral.uf2` | łączy się tylko z lewą |

- `keyboard.toml`: piny, warstwy, tap-hold, combo, bateria
- `vial.json`: układ dla Viala (działa tylko po USB, lewa połówka; odblokowanie: GUI + SYM na lewym kciuku)
- `vendor/`: RMK 0.9.0 z dwiema łatkami, zob. `vendor/README.md`
- `tools/`: kompilacja kodu C clangiem, gdy nie ma `arm-none-eabi-gcc`

Budowanie: `cargo make uf2`. Wejście do bootloadera: dwa razy reset albo przytrzymany skrajny
górny klawisz (Esc / `'`) przy włączaniu połówki.

Lewy OLED (`src/oled/`) pokazuje przez 4 s baterie obu połówek i wyjście, potem gaśnie. Wraca po
zmianie stanu połączenia albo po pierwszym klawiszu po 30 s przerwy.
Prawy OLED i RGB nie działają.

## Deep sleep

`src/deep_sleep.rs`, układ przechodzi w System OFF:

- lewa: po 30 min bez klawisza na obu połówkach,
- prawa: po 30 min bez własnego klawisza albo po 2 min bez łączności z lewą,
- na zasilaniu z USB żadna połówka nie zasypia sama,
- `User8` (warstwa adjust, pozycja `G`) usypia lewą od razu, także na USB; prawa zaśnie po około 2 min.

Budzi dowolny klawisz danej połówki **oprócz skrajnej zewnętrznej kolumny** (lewa: Esc, Tab, Ctrl;
prawa: `'`, RAlt, Enter). Klawisze z tej kolumny trzymane przy starcie uruchamiałyby bootloader.
Każdą połówkę budzi się osobno, klawisz budzący przepada, a łączność wraca po ponownym starcie.

Jeśli klawiatura ma już zapisany układ (z Viala), `User8` trzeba przypisać w Vialu ręcznie
(klawisz własny `Sleep`).

Wersja testowa (sen po 1 min, prawa po 20 s bez lewej): zmienna `CORNE_SLEEP_TEST=1` przy
`cargo make uf2`.
