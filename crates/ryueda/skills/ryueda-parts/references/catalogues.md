# Catalogues: searching suppliers, records, offers

## Sources

```sh run=divider
ryueda parts sources
```

- **`library`.** The project's own libraries. It is always there.
- **`jlc`.** JLCPCB's parts catalogue, downloaded to this machine by `ryueda parts sync jlc` (a long request; `--progress` prints it on stderr, and `ryueda cancel <token>` stops it).
- **`kicad`.** KiCad's symbol and footprint libraries (`ryueda parts sync kicad`, or a KiCad install), which `libcomp create --from … --with symbol,footprint,model` draws on. A sync brings no 3D models: each is fetched from KiCad's own model library when a part first needs it, and kept (`models_from: "fetched"` in `parts sources`; `"installed"` where a KiCad install has them).
- **`digikey`.** Called live with your own keys: `ryueda parts login digikey` reads the client ID and secret on stdin, one a line. Keys stay on this machine, never in a project.

Catalogues, libraries and fetched records are kept in one cache for this machine, never in a project. `ryueda parts sources` answers its path in `cache`: `parts` in `~/.cache/ryueda` on Linux (`$XDG_CACHE_HOME/ryueda` where that is set), `~/Library/Caches/ryueda` on macOS and `%LOCALAPPDATA%\ryueda\cache` on Windows. Set `RYUEDA_CACHE_DIR` to keep it elsewhere.

## Searching

```sh run=divider
ryueda parts search resistor package=0402 --limit 5
ryueda parts search --like myparts_r
```

```text
ryueda parts search capacitor 'capacitance>=100nF' voltage_rating=16V package=0402 --in jlc --basic --stock 1000
ryueda parts search --like top/r1 --in jlc
ryueda parts show lcsc:C1525
ryueda parts show mpn:GRM155R71C104KA88D
```

- **`--in`.** Searches in order (library, jlc, digikey); repeat it for more. `--offline` leaves distributors out.
- **`--basic`.** JLC Basic (or Preferred) parts only, which cost less to assemble. `--stock N` gives at least N in stock.
- **`--like REF`.** Searches with a component's category and parameters: an ID, `lib/<alias>/libcomp/<id>`, or a placed `<block>/<component>`.
- **`parts show`.** Gives every record a key names: `lcsc:C1525`, `digikey:…`, `mpn:<part number>` across sources, or `library:<reference>`. Part numbers are looked up by their letters and digits, so `mpn:` may find one that differs in the rest: the exact one comes first, and each other has an `inexact` entry in `notes`. `libcomp create --from mpn:…` takes only an exact one.

## Offers, alternates and sourcing

```sh run=divider
ryueda libcomp edit myparts_r --offer LCSC=C25744 --alternate Vishay:CRCW040210K0FKED
```

`--offer supplier=sku` replaces the offer list. `--alternate MAKER:MPN` adds a part it may be bought as, and `--alternate-offer MPN SUPPLIER=SKU` gives that one an offer.

```text
ryueda parts configure --help          the assembly house, boards per build, sources, supply findings' severities
ryueda parts refresh                   catalogues and offers the placed parts draw on, fetched again when stale
ryueda bom                             one line per purchasable part, with offers
```

Supply findings (`part_unsourced`, `part_unidentified` and those that `parts configure` sets) appear in `ryueda check`.
