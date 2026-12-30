module orogen;

// Passes in the order the host records them, as entry points: inputs → output.
//
// Once     noiseCompute, rippleCompute, snowCompute → the noise, ripple and snow textures
//          galaxyCompute: noise → the band of the galaxy
//          lookCompute → the looks of biomes and tints
// Tiles    shadeCompute: heights, ground → terrain shade, light returned by the relief
// World    rayTiles, rayPlants: tiles, plants → instances of what rays meet
// Coast    soundCoast, traceCoast, spreadCoast: heights, world → how far land is around the eye
//          gaugeSwell, bendSwell, shelterSea, strikeCoast, layCoast: that, wind → how swell and waves arrive and break there
// Sea      raiseSea, crossSea, laySea: wind → slopes, roughness, foam and heights of the open sea
//          once, layFoam → the lace of thinning foam, floes, ridges and rubble of ice
//          focusLight, layCaustics: slopes → light that waves focus on a bed
// Splash   bendLeaves, landBeads, rideBeads: visible ids and depth of the frame before, plants → how leaves nod, drops on them, droplets
//          flyDrops: droplets, heights, world → droplets, spatter
//          stirWake, pushWake, liftWake: heights, spatter → waves on shallow water
//          dryMarks: spatter, waves → what has got wet
// Day      daySpans, dayKnots, dayLight: heights, ground, world → hours of the sun and the light of the land
// Sky      transmittanceFragment, scatteredFragment, skylightFragment: haze → atmosphere tables
//          sheetShadowFragment, cloudShadowFragment: weather, noise → cloud optical depths
//          skyViewFragment, aerialCompute: atmosphere tables, cloud shadows → sky view, aerial volume
//          domeCompute: weather, noise, atmosphere tables → cloud dome
// Frame    frameCompute: biomes, light at the camera → frame data
// Sun      plantCull, plantCount, plantCut, plantCount: plants → cluster lists
//          clusterMesh, mossTask, mossMesh, leafMesh, brickMesh, viewMesh with sunFragment, leafShadow or viewShadow → sun depths
// Light    scatterCrowns, injectRadiance, gatherLight: voxels, terrain → irradiance volume, where there are no probes
//          lightProbes: world, cells → probes, cells
// Cover    grassTask, grassMesh, gravelTask, gravelMesh, litterTask, litterMesh with sunFragment → grass depth
// Visible  terrainSkyline: heights → skyline around the eye
//          terrainTask, terrainMesh, visibleFragment: tiles, heights, skyline → visible ids, depth
//          twice, the second time for what the first finds hidden
//            depthHorizons: depth → depth horizon
//            plantCull, plantRetry, plantCount, plantCut, plantCount: plants, depth horizon → cluster lists
//            clearSplats, splatBricks: cluster lists, depth → the nearest voxel of each pixel, which splatVertex, splatFragment merge
//            clusterMesh, clusterFragment, leafMesh, leafFragment, viewMesh, viewFragment
//            openTask, openMesh, openFragment, diceTask, diceMesh, visibleFragment: near clusters → what they open into
//          mossTask, mossMesh, gravelFragment: rock surfaces → cushions and tufts
//          grassTask, grassMesh, grassFragment, gravelTask, gravelMesh, litterTask, litterMesh, gravelFragment, looseTask, looseMesh, looseFragment
// Rays     traceSun: visible ids, depth, world, sun depths → sun at pixels
//          lightCells: visible ids, depth, world, cells → cells, or followPaths for `--light paths`
// Resolve  classify: visible ids → pixel lists
//          surveyGround: heights, ground → lie of the land, pixel lists of the ground by what it can hold
//          groundSand, groundSnowfield, groundMeadow, groundCrag, groundAlp, groundBank, groundIce → surfaces of ground out of reach of waves,
//          which lightGround adds to the scene
//          groundShore, groundFrozen, groundSilt, groundSea,
//          resolvePlants, resolveStone, resolveCrowns, resolveGravel, resolveMoss → opaque scene
//          recallClouds, marchClouds: cumuli of the frame before, cloud volume → cumuli
//          rayCheck, for `--light check`: world → scene
// Air      groundFogCompute: depth, heights, fog ceiling, shadow maps, dome → fog and shafts
//          cloudCompute: weather, noise, relief → what a quarter of the rays meet
//          layClouds: that, the cloud map of the frame before → cloud map
//          airLakes, airShores, airSky, airLand, restLakes, rainVertex, rainFragment: opaque scene, depth, fog, aerial volume → scene
// Film     temporalFragment: scene, history → stable frame
//          boltVertex, boltFragment, dropVertex, dropFragment, beadVertex, beadFragment: droplets, drops on leaves, scene, depth → stable frame
//          meterCompute, bloomFragment, wideFragment: stable frame → meter, bloom
//          tonemapFragment: stable frame, bloom, frame data → display
// Chart    mapFragment in place of everything after Tiles: chart, weather → display
// Overlay  quadVertex, quadFragment: panels and glyphs over the finished frame

// Shared records and helpers, noise, wind and the looks of biomes
__include "records.slang"; // written by shaders.rs from the records and constants of catalog
__include "prelude.slang";
__include "noise.slang";
__include "wind.slang";
__include "biomes.slang";

// Sky, weather and light
__include "atmosphere.slang";
__include "night.slang";
__include "weather.slang";
__include "clouds.slang";
__include "light.slang";
__include "shading.slang";
__include "indirect.slang";
__include "sun_shadow.slang";
__include "occlusion.slang";

// Terrain, its materials and water
__include "terrain.slang";
__include "terrain_shade.slang";
__include "materials.slang";
__include "ripple.slang";
__include "ocean.slang";
__include "coast.slang";
__include "floes.slang";
__include "joints.slang";
__include "rock.slang";
__include "ground.slang";
__include "ice.slang";
__include "water.slang";
__include "canopy.slang";

// Plants, stones and ground cover
__include "plants.slang";
__include "seeds.slang";
__include "sprigs.slang";
__include "open.slang";
__include "views.slang";
__include "plant_material.slang";
__include "stone.slang";
__include "patches.slang";
__include "grass.slang";
__include "gravel.slang";
__include "relief.slang";
__include "litter.slang";
__include "splash.slang";
__include "beads.slang";
__include "moss.slang";

// Passes over the whole frame
__include "frame_data.slang";
__include "resolve.slang";
__include "rays.slang";
__include "gather.slang";
__include "probes.slang";
__include "day.slang";
__include "fog.slang";
__include "sky.slang";
__include "temporal.slang";
__include "post.slang";
__include "map.slang";
__include "overlay.slang";
