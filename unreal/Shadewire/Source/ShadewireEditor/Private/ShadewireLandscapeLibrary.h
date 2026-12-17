// A landscape's paint layers for a renderer running a Shadewire landscape material: what its LandscapeLayerSample,
// LandscapeLayerWeight and LandscapeLayerBlend nodes read (the `landscape_layer_<name>` geometric properties) and
// where its layer coordinates are, as images or with the landscape's geometry as USD.

#pragma once

#include "CoreMinimal.h"
#include "Kismet/BlueprintFunctionLibrary.h"

#include "ShadewireLandscapeLibrary.generated.h"

class ALandscapeProxy;

UCLASS()
class UShadewireLandscapeLibrary : public UBlueprintFunctionLibrary
{
	GENERATED_BODY()

public:
	/**
	 * Writes one 8-bit grayscale PNG per paint layer of `Landscape` into `Folder` (`<layer>.png`, the layer's name
	 * with spaces as underscores; one texel per landscape vertex, 255 a full weight), and `landscape.json`: the
	 * layers and their files, the landscape's extent in quads (the texel at (x, y) is the vertex at
	 * (MinX + x, MinY + y) in the landscape's space) and its transform (location in cm, rotation in degrees,
	 * scale: a quad's size in cm). Landscape space is what LandscapeLayerCoords and the landscape's texture
	 * coordinate 0 read. Nothing is modified.
	 */
	UFUNCTION(BlueprintCallable, Category = "Shadewire")
	static bool ExportLandscapeLayers(ALandscapeProxy* Landscape, const FString& Folder);

	/**
	 * Writes `Landscape` as the USD layer `FilePath` (`.usda` or `.usdc`), Z up, 0.01 metres per unit, in the
	 * coordinates Unreal's USD level export gives the rest of the level, so the layer can stand in for that export's
	 * own landscape prim. Its default prim, an Xform named after the actor, holds one Mesh per landscape component
	 * at LOD `Lod` (0: every vertex): two triangles per quad, split as Unreal splits them, normals, `primvars:st`
	 * (landscape coordinates, as texture coordinate 0 reads them) and, per paint layer the component has,
	 * `primvars:landscape_layer_<name>` (its weight, 0 to 1, per vertex). Faces touching a vertex the visibility
	 * layer hides are left out. Each mesh is bound to its component's material (its override, else the
	 * landscape's), lowered with the component's virtual texture writes and written as the USD material export
	 * writes materials: `<Document>.mtlx` and `<Document>.usdc` beside the layer, the textures in `Textures`,
	 * `<Document>` named as `-level=` names it. Nothing is modified.
	 */
	UFUNCTION(BlueprintCallable, Category = "Shadewire")
	static bool ExportLandscapeUsd(ALandscapeProxy* Landscape, const FString& FilePath, int32 Lod = 0);
};
