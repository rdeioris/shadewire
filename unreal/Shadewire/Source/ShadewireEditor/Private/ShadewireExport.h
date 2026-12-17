// Exporting a material: its graph dumped, then (for MaterialX and MDL) lowered and written by the Shadewire library.

#pragma once

#include "CoreMinimal.h"

class UMaterialInterface;
class UPrimitiveComponent;

/** A runtime virtual texture a primitive draws its material into. */
struct FShadewireVirtualTextureWrite
{
	/** The texture's object path, `/Game/RVT/RVT_Env.RVT_Env`. */
	FString Asset;
	/** Its `ERuntimeVirtualTextureMaterialType` name, `BaseColor_Normal_Specular`. */
	FString MaterialType;

	bool operator==(const FShadewireVirtualTextureWrite& Other) const
	{
		return Asset == Other.Asset && MaterialType == Other.MaterialType;
	}
};

/** A landscape's place in the world, for its material's virtual texture functions; a landscape is not rotated. */
struct FShadewireLandscapeTransform
{
	/** The actor's location, in centimetres. */
	FVector Location = FVector::ZeroVector;
	/** The size of a quad along X and Y, in centimetres: the actor's scale. */
	FVector2D QuadSize = FVector2D(100.0, 100.0);

	bool operator==(const FShadewireLandscapeTransform& Other) const
	{
		return Location == Other.Location && QuadSize == Other.QuadSize;
	}
};

/** What a primitive's material is written for: the virtual textures it draws into, and a landscape's transform. */
struct FShadewireVirtualTextureWriter
{
	/** Sorted by asset, so equal lists compare equal. */
	TArray<FShadewireVirtualTextureWrite> Writes;
	TOptional<FShadewireLandscapeTransform> Landscape;

	bool operator==(const FShadewireVirtualTextureWriter& Other) const
	{
		return Writes == Other.Writes && Landscape == Other.Landscape;
	}
};

/**
 * Names the documents of an export that writes materials per writer: `<Material>` for a material written without
 * virtual texture functions, `<Material>_vt<N>` for the N-th distinct writer of the material asked for. Asking again
 * for a material and writer gives the same name.
 */
class FShadewireDocumentNames
{
public:
	FString Name(const UMaterialInterface* Material, const FShadewireVirtualTextureWriter& Writer);

private:
	struct FEntry
	{
		const UMaterialInterface* Material = nullptr;
		FShadewireVirtualTextureWriter Writer;
		FString Name;
	};
	TArray<FEntry> Entries;
	TMap<const UMaterialInterface*, int32> Lists;
};

enum class EShadewireFormat : uint8
{
	/** The `shadewire-unreal-graph` document itself. */
	Graph,
	MaterialX,
	/** An MDL 1.7 module; MDL takes closure trees, so the material always opens into its lobes. */
	Mdl,
};

struct FShadewireExportOptions
{
	EShadewireFormat Format = EShadewireFormat::MaterialX;
	/** The folder the file is written to; textures go to its `textures` folder unless TexturesDir says otherwise. */
	FString OutDir;
	/** The file's name without its extension; empty for the material's name. */
	FString BaseName;
	/** Where textures are written; empty for OutDir's `textures` folder. */
	FString TexturesDir;
	/** Write textures (the document then names them relative to OutDir). */
	bool bTextures = true;
	/** MaterialX: open the material into its closure tree instead of `open_pbr_surface`. */
	bool bLobes = false;
	/**
	 * A landscape layer export (UShadewireLandscapeLibrary::ExportLandscapeLayers: the folder of its
	 * `landscape.json`), or empty. When set, its images are copied beside the file into `<BaseName>_layers`, and the
	 * material's landscape layer weights read them at texture coordinate 0 instead of the geomprops
	 * `landscape_layer_<name>`, so the document needs no host for them.
	 */
	FString LandscapeLayersDir;
	/**
	 * MaterialX: the virtual textures the primitives this document is for draw the material into. Each becomes a
	 * function in the document, `ND_unreal_vt_<asset>` implemented from the material's Runtime Virtual Texture Output,
	 * for a renderer answering other materials' samples of that texture. Empty for a material no primitive draws into
	 * a virtual texture.
	 */
	FShadewireVirtualTextureWriter Writer;
};

struct FShadewireExportResult
{
	bool bOk = false;
	/** The file written. */
	FString Path;
	/** MaterialX: the document's `surfacematerial` name (the material's name, made a valid MaterialX name). */
	FString DocumentName;
	TArray<FString> Warnings;
	FString Error;
};

/** Whether the Shadewire library is loaded and of this plugin's version; `OutWhy` says why not. */
bool ShadewireLibraryReady(FString& OutWhy);

/** Loads the library from the plugin's binaries; call once at startup. */
void ShadewireLoadLibrary();
void ShadewireUnloadLibrary();

FShadewireExportResult ShadewireExport(UMaterialInterface* Material, const FShadewireExportOptions& Options);

/**
 * The virtual textures `Primitive` draws into ("Draw in Virtual Textures") that a Runtime Virtual Texture Volume of
 * its world renders, sorted by asset, and for a landscape component its landscape's transform. A rotated landscape
 * gets no transform (the functions then read its texture coordinate 0 from the host), with a warning in `OutWarning`.
 */
FShadewireVirtualTextureWriter ShadewireVirtualTextureWriter(const UPrimitiveComponent* Primitive, FString& OutWarning);

/** The extension of a format's files, without the dot. */
const TCHAR* ShadewireExtension(EShadewireFormat Format);
