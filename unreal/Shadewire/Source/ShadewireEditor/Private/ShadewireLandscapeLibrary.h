// A landscape's paint layers for a renderer running a Shadewire landscape material: what its LandscapeLayerSample,
// LandscapeLayerWeight and LandscapeLayerBlend nodes read (the `landscape_layer_<name>` geometric properties) and
// where its layer coordinates are.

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
};
