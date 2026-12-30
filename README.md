# Orogen

The Earth at 1:1 scale, as if nobody had ever built on it. It is today's planet, with its coasts, mountains, rivers, forests and weather where you know them, and without cities, roads, fields, dams or reservoirs. Less a reconstruction than a dream of a place you would recognise: fly from orbit down to a single leaf, or land and walk.

![The Faroes, Ama Dablam, Wotans Throne, Dune 45, the Cuernos del Paine and Yosemite Valley, as the engine draws them](docs/views.jpg)

It is a tech demo with an engine of its own, made for one machine, at native 4K and 60 fps. [ARCHITECTURE.md](ARCHITECTURE.md) tells how it works and where to change it.

## Run

    ./play.sh

It builds what changed and opens the world, in about a second. Arguments go to `target/orogen`, which it builds. The first time it also fetches the baked Earth, the textures and the sounds, 9.3 GB; when that breaks off, run it again and it goes on.

It needs:

- Linux with Wayland, and an RTX 5080.
- Rust 1.100 or later, Clang, and the development files of Vulkan, Wayland, its protocols, xkbcommon and PulseAudio, through which PipeWire plays too. On Fedora: `vulkan-loader-devel`, `wayland-devel`, `wayland-protocols-devel`, `libxkbcommon-devel` and `pulseaudio-libs-devel`.
- `slangc` from the [Vulkan SDK](https://vulkan.lunarg.com/sdk/home), installed or copied to `tools/vulkan-sdk`.
- Python 3, and 20 GB of room.

| Input | |
|---|---|
| W A S D, mouse | Fly level, whichever way you look, as a Minecraft spectator does. Speed scales with height above ground. |
| Space, Shift | Up and down, as far as 20,000 km. |
| Ctrl, scroll | Sprint, eight times faster; change speed. |
| Esc | The menu: time of day, weather, speed, settings, quit. It also opens when the window loses focus. |
| F10 | The settings, also in the menu: resolution, fullscreen, sound, field of view, mouse speed, readout. In fullscreen a lower resolution is enlarged to the screen, which spares a slower card. |
| M | The map: the globe, the camera, and by name the places whose ground is known down to 30 m or finer. Click any point or name to travel there; drag to turn the globe, scroll to zoom, V for the weather (cloud grey, rain blue, snow pale, dust brown). |
| G | Walk or fly. On foot W A S D walk, Ctrl runs and Space jumps. Tree trunks and slopes steeper than 45° stop you. Deep water floats you, and thick ice bears you. |
| F | Weather: as the fronts bring it; a front everywhere, which is a thunderstorm, a blizzard or a dust storm as the climate has it; a closed low sheet everywhere; no fronts anywhere. |
| [ ] | Hold to run time back or forward, two hours a second, through the days and seasons of the year; the sun and the weather follow. |
| L | The next way to light the world. |
| F2 | Report a problem, also in the menu. The frame freezes: click what is wrong, say what it is, and Enter saves both to `feedback/` with everything needed to find the spot again. |
| F3 | Mark the ground in the middle of the view as the next point of the last ridge in [`earth/shapes.txt`](ARCHITECTURE.md#shaping-the-ground). |
| F5 | Take in all that was edited since: shaders, lists and the program itself. Shapes of the ground show as soon as they are saved. |
| F1, F11 | Readout; fullscreen. |

The title bar shows position and biome, whether the camera walks or flies and how fast, the date and time by the sun there, frame rate, tile and plant counts, the weather at the camera, and the content hash of the tile under it.

| Argument | |
|---|---|
| `--pos LATITUDE,LONGITUDE,ABOVE_GROUND_M` | In degrees north and east. Set the height to 0 to start on foot. |
| `--alt ABOVE_SEA_M` | Hold the camera so high above the sea, whatever the height and the ground below it. |
| `--look BEARING,PITCH` | Start facing that way, in degrees; the bearing is clockwise from north. |
| `--fov DEG`, `--roll DEG` | Vertical field of view, 57.3 by default, and how far the camera leans to the right. |
| `--day N`, `--hour H` | The day of the year from 1, by default 152, and the hour by the sun there, by default 15. |
| `--walk SECONDS` | On foot, walk ahead for that long before the screenshot. |
| `--weather fronts\|storm\|overcast\|off` | Start in that weather; the default is fronts. |
| `--wind FROM,SPEED` | Let a steady wind blow from this bearing, in m/s. |
| `--light NAME` | How surfaces take their light: `raster`, `paths`, `cache`, `canopy`, `streamed`, `selective`, `full`, or `check` for what rays meet. The default is `full`. [Lighting](ARCHITECTURE.md#lighting) |
| `--map` | Start in the map. |
| `--size WIDTH,HEIGHT` | Request a window in physical pixels, default 1920,1080. |
| `--uncapped` | No vsync. |
| `--bench SECONDS` | After warmup, pan and move sideways with vsync off. Print average FPS, median, p99 and worst frame times, and the count above 60 FPS. An optional `--shot` captures the end of the run. |
| `--shot FILE.png` | Save one frame a fixed number of frames after streaming settles, print the title bar, exit. |
| `--cut LEFT,TOP,WIDTH,HEIGHT` | Keep that part of a picture, in pixels. The lens darkens towards its corners. |
| `--develop STOPS,VIGNETTE,SATURATION` | Develop a picture otherwise than `0,0.08,1`: stops on top of what the meter gives, how much of its falloff the lens shows, and the saturation. |
| `--grain STOPS` | Give a picture the grain of film, 0.1 being plain to see. |
| `--grade SLOPE,OFFSET,POWER,SHOULDER` | Grade a picture, each for red, green and blue: twelve numbers, `1,1,1,0,0,0,1,1,1,0,0,0` being none. The shoulder is one over the white that a colour nears. |
| `bake [all \| STEP... \| at LATITUDE LONGITUDE \| sight NAME...]` | Find the waters, streams and climate of the Earth again and exit: where a rule or [a list](ARCHITECTURE.md#editing-the-earth) has changed, all, only [some steps](ARCHITECTURE.md#baking), or only the waters about a place. Or fetch the finer ground of a sight. |
| `worldhash` | Print the world's hash and exit. |
| `modelhash` | Print the hash of the built plant and rock models and exit. |
| `sheet PREFIX [VARIANT...]` | Draw every species without the GPU to `PREFIX3.png`, or to a picture for each of these variants, and exit. |

## Licence

The program is under the [MIT licence](LICENSE). The data that it shows is not ours, and stays under the terms below.

## Credits

All data may be used, changed and published, also for money, by those who name its makers. Whoever passes the baked files on must pass on these credits, and the duties of the Copernicus licence and of the Faroese terms with them.

**Ground and water**

- Ground: Ho, Y.-F. and Hengl, T., *Global Ensemble Digital Terrain Model 30m (GEDTM30)* v1.2, OpenGeoHub, [doi:10.5281/zenodo.18887460](https://doi.org/10.5281/zenodo.18887460), CC BY 4.0. It is made from the Copernicus DEM and from ALOS World 3D (© JAXA).
- Water, islands and Antarctica: produced using Copernicus WorldDEM-30 and WorldDEM-90 © DLR e.V. 2010–2014 and © Airbus Defence and Space GmbH 2014–2018, provided under COPERNICUS by the European Union and ESA; all rights reserved. The organisations in charge of the Copernicus programme by law or by delegation do not incur any liability for any use of the Copernicus WorldDEM-30 and WorldDEM-90. ([licence](https://dataspace.copernicus.eu/sites/default/files/media/files/2025-06/copernicus_contributing_mission_data_access_v2_cop_dem_licenses.pdf))
- Lakes, dams and reservoirs: Messager, M. L. et al. 2016, *HydroLAKES* v1.0, [doi:10.1038/ncomms13603](https://doi.org/10.1038/ncomms13603), © the authors, CC BY 4.0; Lehner, B. et al. 2024, *Global Dam Watch* v1.0, [doi:10.6084/m9.figshare.25988293](https://doi.org/10.6084/m9.figshare.25988293), CC BY 4.0: this product incorporates data from the GDW database © Global Dam Watch (2024); Hao, Z. 2026, *Global Reservoir Dataset*, [doi:10.5281/zenodo.19547174](https://doi.org/10.5281/zenodo.19547174), CC BY 4.0.
- Gokyo lake locations checked against Zanaga, D. et al. 2022, *ESA WorldCover 10 m 2021 v200*, [doi:10.5281/zenodo.7254221](https://doi.org/10.5281/zenodo.7254221), © ESA WorldCover project 2021, CC BY 4.0.
- Where rivers truly fall: [GeoNames](https://www.geonames.org), CC BY 4.0; U.S. Geological Survey, *Geographic Names Information System*, public domain; Natural Resources Canada, *Canadian Geographical Names*, [Open Government Licence – Canada](https://open.canada.ca/en/open-government-licence-canada).
- Rivers, lakes and flats that this water lacks, and lakes that are seldom wet: Pekel, J.-F., Cottam, A., Gorelick, N. and Belward, A. S. 2016, *High-resolution mapping of global surface water and its long-term changes*, [doi:10.1038/nature20584](https://doi.org/10.1038/nature20584), source: EC JRC/Google, free of charge and without restriction of use.
- Valleys that were dammed after the year 2000, the tops of Asia's giants and some lonely islands: NASA, *Shuttle Radar Topography Mission* 1 arc-second, public domain, from OpenTopography.
- Courses of great rivers, which guide our own: Linke, S. et al. 2019, *RiverATLAS* v1.0, [doi:10.6084/m9.figshare.9890531](https://doi.org/10.6084/m9.figshare.9890531), CC BY 4.0.
- Sea floor, how each depth of it was found, and the beds under ice: GEBCO Bathymetric Compilation Group 2026, *The GEBCO_2026 Grid*, NERC EDS British Oceanographic Data Centre NOC, [doi:10.5285/4f68d5c7-45eb-f999-e063-7086abc036fa](https://doi.org/10.5285/4f68d5c7-45eb-f999-e063-7086abc036fa), public domain.
- Where land and shelf lie, by half degrees, for the way the globe unfolds: NOAA National Centers for Environmental Information 2022, *ETOPO 2022*, [doi:10.25921/fd45-gt74](https://doi.org/10.25921/fd45-gt74). None of its heights goes into the world.
- Finer ground of the Faroe Islands: Data from the Faroese Environment Agency, Umhvørvisstovan: height model of 10 m (2009), 2 m contours of Vágar (2009), shoreline, December 2026. ([terms](https://www.foroyakort.fo/um-foeroyakort/terms-and-conditions-in-english))

**Finer ground of the sights**

All of it was moved to our lattice, mended where surveys left holes or works of people, and faded into the ground around it. The pillars and domes of twelve sights are too slender for cells of 30 m, so they were carved where joints would part the rock, as much of it as the measured mean height tells. Ball's Pyramid is drawn after its measures and photographs.

- The United States: U.S. Geological Survey, *3D Elevation Program*, digital elevation models of 1 m from flights of 2016 to 2025 and of 1/3 arc-second, public domain; data available from the U.S. Geological Survey, National Geospatial Program ([terms](https://www.usgs.gov/faqs/what-are-terms-uselicensing-map-services-and-data-national-map)). In the 1 m models we closed the ground over roads and over the museum of Meteor Crater, and smoothed walls that overhang.
- Roads, over which that ground closes: U.S. Geological Survey, *The National Map*, National Transportation Dataset, with lines of the U.S. Census Bureau (TIGER/Line) and the U.S. Forest Service, public domain.
- Europe south of 58 degrees: the terrain models of the surveys below, joined by [Mapterhorn](https://mapterhorn.com/attribution); all of them moved, mended and faded into our ground.
  - Switzerland: *swissALTI3D*, © swisstopo.
  - France: IGN, *MNT LiDAR HD*, September 2026, and *RGE ALTI*, [Licence Ouverte 2.0](https://github.com/etalab/licence-ouverte/blob/master/open-licence.md).
  - Italy: Tarquini, S., Isola, I., Favalli, M., Battistini, A. and Dotta, G. 2023, *TINITALY* 1.1, INGV, [doi:10.13127/tinitaly/1.1](https://doi.org/10.13127/tinitaly/1.1), CC BY 4.0.
  - Aosta Valley: Dati estratti dal Modello Digitale del Terreno (DTM) della Regione Autonoma Valle d'Aosta, CC BY 4.0.
  - Piedmont: Regione Piemonte, *Ripresa aerea ICE 2009-2011, DTM 5*, CC BY 4.0.
  - Lombardy: Regione Lombardia, *DTM 5x5, ed. 2015*, CC BY 4.0.
  - South Tyrol: Autonome Provinz Bozen - Südtirol, *Digitales Geländemodell 2,5 m*, CC0 1.0.
  - Trentino: Provincia Autonoma di Trento, *LiDAR DTM PAT 2014/2018, 5 m*, CC BY 4.0.
  - Sardinia: Regione Autonoma della Sardegna, *DTM 1 m, fascia costiera 2008 e centri urbani 2013*, CC BY 4.0.
  - Austria: BEV, *Digitales Geländehöhenmodell (ALS-DGM)*, CC BY 4.0.
  - Salzburg: Land Salzburg, *Digitales Geländemodell 1 m*, CC BY 4.0.
  - Upper Austria: Land Oberösterreich, *Digitales Geländemodell (DGM)*, CC BY 4.0.
  - Carinthia: Land Kärnten - data.gv.at, *Digitales Gelände- und Oberflächenmodell*, CC BY 4.0.
  - Bavaria: Bayerische Vermessungsverwaltung - www.geodaten.bayern.de, *DGM1*, CC BY 4.0, changed.
  - Saxony: GeoSN, *DGM1*, [dl-de/by-2-0](https://www.govdata.de/dl-de/by-2-0), data changed.
  - Rhineland-Palatinate: ©GeoBasis-DE / LVermGeoRP 2025, *DGM1*, [dl-de/by-2-0](https://www.govdata.de/dl-de/by-2-0), www.lvermgeo.rlp.de, data changed.
  - Mecklenburg-Vorpommern: © GeoBasis-DE/M-V 2025, *DGM1*, CC BY 4.0.
  - Czechia: ČÚZK, *DMR 4G*, CC BY 4.0.
  - Slovakia: ÚGKK SR, *DMR 5.0*, CC BY 4.0.
  - Poland: GUGiK, *Numeryczny Model Terenu*, from the state's geodetic resource (PZGiK), changed.
  - Slovenia: Agencija Republike Slovenije za okolje (ARSO), *DMR, lidar 1 m*, CC BY 4.0.
  - Denmark: Klimadatastyrelsen, *Danmarks Højdemodel - Terræn*, CC BY 4.0.
  - Spain and Gibraltar: Obra derivada de MDT02 2015-2021, MDT05 y MDT50 2022-2025 CC-BY 4.0 scne.es, also from the [height service](https://servicios.idee.es/wcs-inspire/mdt) of the Instituto Geográfico Nacional.
  - Madeira: Instituto Geográfico Português / Direção Regional do Ordenamento do Território, *Modelo Digital do Terreno da Ilha da Madeira, 10 m*, CC BY 4.0.
  - England: *LIDAR Composite DTM 1 m*, © Environment Agency copyright and/or database right 2022. All rights reserved. [Open Government Licence v3.0](https://www.nationalarchives.gov.uk/doc/open-government-licence/version/3/).
  - Wales: Welsh Government and Natural Resources Wales, *LiDAR DTM 1 m*, Open Government Licence v3.0.
  - Scotland: *LiDAR for Scotland Phase 1*, Crown copyright Scottish Government, SEPA and Scottish Water (2012), Open Government Licence v3.0.
  - Northern Ireland: Land & Property Services, *OSNI Open Data 10M DTM*, Crown copyright, Open Government Licence v3.0.
- New Zealand: *New Zealand LiDAR 1m DEM* and *New Zealand Contour-Interpolated 8m DEM* (made by Geographx), sourced from the LINZ Data Service and licensed by Toitū Te Whenua Land Information New Zealand for re-use under CC BY 4.0, December 2026. ([terms](https://www.linz.govt.nz/products-services/data/licensing-and-using-data/attributing-elevation-or-aerial-imagery-data)) At Milford Sound, the Cleddau mouth follows [Retrolens](https://retrolens.co.nz/) survey SN72, 1938 (Crown copyright, LINZ CC BY 3.0 NZ), before the runway and training banks.
- New South Wales: *NSW 5 m elevation*, © Spatial Services, December 2026, [CC BY 3.0 AU](https://creativecommons.org/licenses/by/3.0/au/).
- Australia's coasts: *Digital Elevation Model (DEM) of Australia derived from LiDAR 5 Metre Grid*, © Commonwealth of Australia (Geoscience Australia) 2015, [ga/89644](https://pid.geoscience.gov.au/dataset/ga/89644), CC BY 4.0.
- Tasmania: *Tasmanian 2 metre Digital Elevation Model*, 2021, The LIST © State of Tasmania, [from Source Cooperative](https://source.coop/alexgleith/tasmania-dem-2m), CC BY 3.0 AU.
- Canada: *High Resolution DEM Mosaic*, *Medium Resolution DEM* and *Canadian DEM*, Natural Resources Canada. Contains information licensed under the [Open Government Licence – Canada](https://open.canada.ca/en/open-government-licence-canada).
- Japan: made from the elevation tiles (標高タイル) of the Geospatial Information Authority of Japan (出典：国土地理院, [地理院タイル一覧](https://maps.gsi.go.jp/development/ichiran.html)), December 2026, processed for this world.
- Taiwan: *2024 edition of the 20-meter grid digital terrain model*, Department of Land Administration, Ministry of the Interior, [data.gov.tw 169807](https://data.gov.tw/en/datasets/169807), [Open Government Data License 1.0](https://data.gov.tw/en/license).
- Antarctica and South Georgia: Howat, I. et al. 2022, *The Reference Elevation Model of Antarctica – Mosaics, Version 2*, [doi:10.7910/DVN/EBW8UC](https://doi.org/10.7910/DVN/EBW8UC), CC BY 4.0. DEMs provided by the Byrd Polar and Climate Research Center and the Polar Geospatial Center under NSF-OPP awards 1043681, 1542736, 1543501, 1559691, 1810976, and 2129685. Its heights stand above the sea by the geoid EGM2008 of the National Geospatial-Intelligence Agency, public domain.
- The Cape Peninsula: City of Cape Town, *Ground Level Map 2m Contours* (2019), [Open Data Portal](https://odp-cctegis.opendata.arcgis.com), December 2026, free for any use by the city's [open data policy](https://www.capetown.gov.za/media/vg2plaql/open_data_policy.pdf).
- Réunion: IGN, *MNT LiDAR HD* and *RGE ALTI*, [data.gouv.fr](https://www.data.gouv.fr/datasets/mnt-lidar-hd), [Licence Ouverte 2.0](https://www.etalab.gouv.fr/wp-content/uploads/2017/04/ETALAB-Licence-Ouverte-v2.0.pdf).
- Norway: *DTM 1 m* from [hoydedata.no](https://hoydedata.no), © Kartverket, CC BY 4.0, whose ground we closed over roads known from the *Nasjonal vegdatabank* of Statens vegvesen, [NLOD 2.0](https://data.norge.no/nlod/en/2.0).
- The Arctic: Porter, C. et al. 2023, *ArcticDEM – Mosaics, Version 4.1*, [doi:10.7910/DVN/3VDC4W](https://doi.org/10.7910/DVN/3VDC4W), and 2018, *Version 3*, [doi:10.7910/DVN/OHHUKH](https://doi.org/10.7910/DVN/OHHUKH), CC BY 4.0. DEMs provided by the Polar Geospatial Center under NSF-OPP awards 1043681, 1559691, 1542736, 1810976, and 2129685.
- Nepal: Paudel, A. 2026, *NepalDTM* v2.1, [doi:10.5281/zenodo.24483836](https://doi.org/10.5281/zenodo.24483836), CC BY 4.0; the Khumbu: Berthier, E. 2022, *Pléiades DEM of 23 March 2017*, [doi:10.5281/zenodo.6979691](https://doi.org/10.5281/zenodo.6979691), CC BY 4.0.
- French Polynesia: Section Cadastre-Topographie de la Polynésie française, *Modèles numériques de terrain des îles*, [data.gouv.fr](https://www.data.gouv.fr/datasets/modeles-numerique-de-terrain-mnt-des-iles-de-la-polyensie-francaise), CC BY 4.0.
- Rio de Janeiro: Instituto Pereira Passos (PCRJ), *Modelo Digital de Terreno*, CC BY 4.0, changed.
- The rest of the world: the Copernicus WorldDEM-30 and GEDTM30 named above, and where these lack summits, NASA JPL 2020, *NASADEM*, [doi:10.5067/MEaSUREs/NASADEM/NASADEM_HGT.001](https://doi.org/10.5067/MEaSUREs/NASADEM/NASADEM_HGT.001), public domain, all three from OpenTopography; the heights of Roraima and Kukenán after NASA's ICESat-2, public domain.

**Rock**

- Kinds of rock: Sayre, R. 2023, *World Ecological Land Units (ELUs) 2015*, U.S. Geological Survey, [doi:10.5066/P9WRNPTN](https://doi.org/10.5066/P9WRNPTN), public domain, whose lithology follows Hartmann, J. and Moosdorf, N. 2012, [doi:10.1029/2012GC004370](https://doi.org/10.1029/2012GC004370).
- Colour of bare ground: Schaaf, C. and Wang, Z. 2021, *MODIS/Terra+Aqua BRDF/Albedo Nadir BRDF-Adjusted Ref Daily L3 Global – 500m V061*, NASA EOSDIS Land Processes DAAC, [doi:10.5067/MODIS/MCD43A4.061](https://doi.org/10.5067/MODIS/MCD43A4.061), public domain, from Microsoft's Planetary Computer.

**Climate, plants, sand and ice**

- Climate: Karger, D. N. et al. 2017, *CHELSA V2.1*, 1981–2010, [doi:10.1038/sdata.2017.122](https://doi.org/10.1038/sdata.2017.122), and Brun, P. et al. 2022, [doi:10.16904/envidat.332](https://doi.org/10.16904/envidat.332), CC0 1.0, corrected against gauges, glaciers and tree lines.
- Island gauges: WMO, [Climatological Standard Normals 1991–2020](https://www.ncei.noaa.gov/products/wmo-climate-normals), precipitation totals from NOAA NCEI accession 0253808.
- Rain as gauges and satellites have it: Funk, C. et al. 2026, *CHIRPS version 3*, Climate Hazards Center, UC Santa Barbara, [doi:10.15780/G2JQ0P](https://doi.org/10.15780/G2JQ0P), CC BY 4.0.
- Plants without people: Bonannella, C., Hengl, T., Leal Parente, L. and de Bruin, S. 2023, [doi:10.5281/zenodo.7822868](https://doi.org/10.5281/zenodo.7822868), CC BY 4.0, turned into biomes.
- Dunes: Zheng, Z. et al. 2024, *GSDP30*, [doi:10.5281/zenodo.13907012](https://doi.org/10.5281/zenodo.13907012), CC BY 4.0; Gunn, A. 2026, *dune-world* v1.0.0, [doi:10.5281/zenodo.20054674](https://doi.org/10.5281/zenodo.20054674), MIT.
- Ice: Natural Earth 5.1.2, public domain; RGI 7.0 Consortium 2023, *Randolph Glacier Inventory 7.0*, [doi:10.5067/f6jmovy5navz](https://doi.org/10.5067/f6jmovy5navz), CC BY 4.0, including outlines from [OGGM](https://cluster.klima.uni-bremen.de/~oggm/gdirs/oggm_v1.7/2026.11/default_dx/RGI70G/b_010/L1/) mapped to distances at 64 m.
- Where ice sheets have lain, which tells natural ponds from people's and which glaciers speak for the snow line: Lucas, E. et al. 2026, *ICE-NADI-1*, [doi:10.5281/zenodo.24204118](https://doi.org/10.5281/zenodo.24204118), CC BY 4.0; Dalton, A. S. et al. 2023, *NADI-1*, [doi:10.5281/zenodo.8161764](https://doi.org/10.5281/zenodo.8161764), CC BY 4.0; Hughes, A. L. C. et al. 2015, *DATED-1*, [doi:10.1594/PANGAEA.848117](https://doi.org/10.1594/PANGAEA.848117), CC BY 3.0; Leger, T. P. M. et al. 2024, *PaleoGrIS 1.0*, [doi:10.17632/nh57cz4gys.1](https://doi.org/10.17632/nh57cz4gys.1), CC BY 4.0; Gowan, E. J. 2019, [doi:10.1594/PANGAEA.905800](https://doi.org/10.1594/PANGAEA.905800), CC BY 4.0.

**Surfaces, stars and techniques**

- Surface scans: ambientCG and Poly Haven, CC0, [listed here](assets/materials/manifest.toml). Rocks: Poly Haven, CC0, and NASA, [listed here](assets/scans/manifest.toml).
- Sounds: rendered with [earshot](https://github.com/Leonxlnx/earshot) from what it learned of recordings in the public domain, free for any use, listed [here](assets/sound/sounds.json) and [here](assets/sound/fall.json).
- Stars: Hoffleit, D. and Warren, W. H. 1991, [Bright Star Catalogue](http://tdc-www.harvard.edu/catalogs/bsc5.html), 5th revised edition, public domain.
- Techniques for the streaming world and the Vulkan renderer: the [Blueprint Bin guides](https://github.com/portons/blueprintbin/tree/b6856bf4a372957497c98d0f58295ac384d21090/content/techniques), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), adapted.
- Mesh simplification after [meshoptimizer](https://github.com/zeux/meshoptimizer) ([licence](assets/clod/LICENSE)). Lettering: Marcellus ([licence](engine/fonts/OFL.txt)).
