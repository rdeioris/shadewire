// Batch export from the command line:
//   UnrealEditor-Cmd <project> -run=ShadewireExport (-materials=/Game/A.A,/Game/B.B | -folder=/Game/Dir)
//       -out=<dir> [-format=json|mtlx|mdl] [-lobes] [-notextures]
//   UnrealEditor-Cmd <project> -run=ShadewireExport -level=/Game/Maps/Map -out=<dir> [-format=mtlx] ...
//   UnrealEditor-Cmd <project> -run=ShadewireExport -level=/Game/Maps/Map -landscape=<actor> (-usd=<file> | -out=<dir>) [-lod=<n>]
// Writes one file per material, named after it, with its textures under <dir>/textures. `-lobes` writes MaterialX
// as a closure tree instead of `open_pbr_surface`; MDL is always one. `-level` writes the materials of a level's
// primitives (its persistent level's actors), once per list of runtime virtual textures their primitives draw them
// into (`<Material>_vt<N>`, with a function per texture; `<Material>` for primitives drawing into none), and
// `bindings.json`, each document's primitives. `-landscape` writes that level's landscape actor (label or name) as a
// USD layer with one mesh per component (UShadewireLandscapeLibrary::ExportLandscapeUsd), at `-usd`, else
// `<dir>/<label>.usdc`, at LOD `-lod` (0, every vertex, by default), its documents beside it.

#pragma once

#include "Commandlets/Commandlet.h"

#include "ShadewireExportCommandlet.generated.h"

UCLASS()
class UShadewireExportCommandlet : public UCommandlet
{
	GENERATED_BODY()

public:
	UShadewireExportCommandlet();

	virtual int32 Main(const FString& Params) override;
};
