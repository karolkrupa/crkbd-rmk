# vendor/rmk

Kopia crate'a `rmk` 0.9.0 z crates.io z jedną łatką.

## Szybsze łączenie prawej połówki

**Po co:** lewa po 15 s bez odpowiedzi zapomina adres prawej i szuka jej od nowa, a wtedy nie
rozpoznaje rozgłaszania kierowanego (directed), od którego prawa zaczyna po starcie.

**Co zmienione:** `src/split/ble/peripheral.rs`: rozgłaszanie kierowane trwa 2 s zamiast 10 s.

## Powrót do czystego RMK

Żeby wrócić do czystego RMK, w `Cargo.toml` zamień
`path = "vendor/rmk"` na `version = "0.9"` i usuń ten katalog.
