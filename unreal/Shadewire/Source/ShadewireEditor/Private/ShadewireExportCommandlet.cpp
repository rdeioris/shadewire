#include "ShadewireExportCommandlet.h"

#include "ShadewireExport.h"
#include "ShadewireJson.h"
#include "ShadewireLandscapeLibrary.h"

#include "AssetRegistry/AssetRegistryModule.h"
#include "AssetRegistry/IAssetRegistry.h"
#include "Components/PrimitiveComponent.h"
#include "Engine/Level.h"
#include "Engine/World.h"
#include "GameFramework/Actor.h"
#include "LandscapeComponent.h"
#include "LandscapeProxy.h"
#include "Materials/MaterialInterface.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"

#include UE_INLINE_GENERATED_CPP_BY_NAME(ShadewireExportCommandlet)

DEFINE_LOG_CATEGORY_STATIC(LogShadewire, Log, All);

UShadewireExportCommandlet::UShadewireExportCommandlet()
{
	IsClient = false;
	IsEditor = true;
	IsServer = false;
	LogToConsole = true;
}

namespace
{
	/** The materials named by `-materials=` or found under `-folder=`, sorted by path. */
	TArray<UMaterialInterface*> FindMaterials(const TMap<FString, FString>& Params)
	{
		TArray<UMaterialInterface*> Materials;
		if (const FString* List = Params.Find(TEXT("materials")))
		{
			TArray<FString> Paths;
			List->ParseIntoArray(Paths, TEXT(","));
			for (const FString& Path : Paths)
			{
				if (UMaterialInterface* Material = LoadObject<UMaterialInterface>(nullptr, *Path))
				{
					Materials.Add(Material);
				}
				else
				{
					UE_LOG(LogShadewire, Error, TEXT("No material at %s"), *Path);
				}
			}
		}
		if (const FString* Folder = Params.Find(TEXT("folder")))
		{
			IAssetRegistry& Registry = FAssetRegistryModule::GetRegistry();
			Registry.SearchAllAssets(true);
			TArray<FAssetData> Assets;
			Registry.GetAssetsByPath(FName(**Folder), Assets, true);
			Assets.Sort([](const FAssetData& A, const FAssetData& B) { return A.GetObjectPathString() < B.GetObjectPathString(); });
			for (const FAssetData& Asset : Assets)
			{
				if (UMaterialInterface* Material = Cast<UMaterialInterface>(Asset.GetAsset()))
				{
					Materials.Add(Material);
				}
			}
		}
		return Materials;
	}

	/** One document of a level export: a material, and what the primitives bound to it draw it into. */
	struct FVariant
	{
		UMaterialInterface* Material = nullptr;
		FShadewireVirtualTextureWriter Writer;
		TArray<FString> Primitives;
		FString Document;
	};

	/** The materials of a primitive: a landscape component's landscape material, any other's used materials. */
	TArray<UMaterialInterface*> PrimitiveMaterials(UPrimitiveComponent* Primitive)
	{
		TArray<UMaterialInterface*> Materials;
		if (const ULandscapeComponent* Landscape = Cast<ULandscapeComponent>(Primitive))
		{
			Materials.Add(Landscape->GetLandscapeMaterial());
		}
		else
		{
			Primitive->GetUsedMaterials(Materials);
		}
		Materials.RemoveAll([](const UMaterialInterface* Material) { return Material == nullptr; });
		return Materials;
	}

	/**
	 * `-level=`: every material of the level's primitives, written once per list of virtual textures its primitives
	 * draw it into: `<Material>` for primitives that draw into none, `<Material>_vt<N>` for the N-th list, each with
	 * the functions of its list. `bindings.json` lists each document's primitives: the binding is the link between
	 * the virtual textures' writers and their documents.
	 */
	/**
	 * The level at `LevelPath`, loaded. Its components are not registered, so their world transforms are computed
	 * here: a landscape's transform (its virtual texture functions, its vertices) needs them.
	 */
	UWorld* LoadLevel(const FString& LevelPath)
	{
		UWorld* World = LoadObject<UWorld>(nullptr, *LevelPath);
		if (!World || !World->PersistentLevel)
		{
			UE_LOG(LogShadewire, Error, TEXT("No level at %s"), *LevelPath);
			return nullptr;
		}
		for (AActor* Actor : World->PersistentLevel->Actors)
		{
			if (!Actor)
			{
				continue;
			}
			TInlineComponentArray<USceneComponent*> Components(Actor);
			for (USceneComponent* Component : Components)
			{
				if (!Component->IsRegistered())
				{
					Component->UpdateComponentToWorld();
				}
			}
		}
		return World;
	}

	int32 ExportLevel(const FString& LevelPath, const FShadewireExportOptions& BaseOptions)
	{
		UWorld* World = LoadLevel(LevelPath);
		if (!World)
		{
			return 1;
		}
		TArray<FVariant> Variants;
		for (AActor* Actor : World->PersistentLevel->Actors)
		{
			if (!Actor)
			{
				continue;
			}
			TInlineComponentArray<UPrimitiveComponent*> Primitives(Actor);
			for (UPrimitiveComponent* Primitive : Primitives)
			{
				FString Warning;
				const FShadewireVirtualTextureWriter Writer = ShadewireVirtualTextureWriter(Primitive, Warning);
				if (!Warning.IsEmpty())
				{
					UE_LOG(LogShadewire, Warning, TEXT("%s"), *Warning);
				}
				for (UMaterialInterface* Material : PrimitiveMaterials(Primitive))
				{
					FVariant* Variant = Variants.FindByPredicate([&](const FVariant& V) { return V.Material == Material && V.Writer == Writer; });
					if (!Variant)
					{
						Variant = &Variants.AddDefaulted_GetRef();
						Variant->Material = Material;
						Variant->Writer = Writer;
					}
					Variant->Primitives.AddUnique(Primitive->GetPathName());
				}
			}
		}

		int32 Failures = 0;
		FShadewireDocumentNames Names;
		for (FVariant& Variant : Variants)
		{
			FShadewireExportOptions Options = BaseOptions;
			Options.Writer = Variant.Writer;
			Options.BaseName = Names.Name(Variant.Material, Variant.Writer);
			const FShadewireExportResult Result = ShadewireExport(Variant.Material, Options);
			for (const FString& Warning : Result.Warnings)
			{
				UE_LOG(LogShadewire, Warning, TEXT("%s: %s"), *Options.BaseName, *Warning);
			}
			if (Result.bOk)
			{
				UE_LOG(LogShadewire, Display, TEXT("Wrote %s for %d primitives"), *Result.Path, Variant.Primitives.Num());
				Variant.Document = FPaths::GetCleanFilename(Result.Path);
			}
			else
			{
				UE_LOG(LogShadewire, Error, TEXT("%s: %s"), *Options.BaseName, *Result.Error);
				++Failures;
			}
		}

		FShadewireJson Json;
		Json.BeginObject();
		Json.Key(TEXT("format"));
		Json.String(TEXT("shadewire-unreal-bindings"));
		Json.Key(TEXT("version"));
		Json.Int(1);
		Json.Key(TEXT("level"));
		Json.String(World->GetPathName());
		Json.Key(TEXT("documents"));
		Json.BeginArray();
		for (const FVariant& Variant : Variants)
		{
			if (Variant.Document.IsEmpty())
			{
				continue;
			}
			Json.BeginObject();
			Json.Key(TEXT("document"));
			Json.String(Variant.Document);
			Json.Key(TEXT("material"));
			Json.String(Variant.Material->GetPathName());
			Json.Key(TEXT("virtual_textures"));
			Json.BeginArray();
			for (const FShadewireVirtualTextureWrite& Write : Variant.Writer.Writes)
			{
				Json.BeginObject();
				Json.Key(TEXT("asset"));
				Json.String(Write.Asset);
				Json.Key(TEXT("material_type"));
				Json.String(Write.MaterialType);
				Json.EndObject();
			}
			Json.EndArray();
			Json.Key(TEXT("primitives"));
			Json.BeginArray();
			for (const FString& Primitive : Variant.Primitives)
			{
				Json.String(Primitive);
			}
			Json.EndArray();
			Json.EndObject();
		}
		Json.EndArray();
		Json.EndObject();
		const FString Bindings = BaseOptions.OutDir / TEXT("bindings.json");
		if (!FFileHelper::SaveStringToFile(Json.Text(), *Bindings, FFileHelper::EEncodingOptions::ForceUTF8WithoutBOM))
		{
			UE_LOG(LogShadewire, Error, TEXT("Could not write %s"), *Bindings);
			++Failures;
		}
		return Failures ? 1 : 0;
	}

	/**
	 * `-landscape=` with `-level=`: the level's landscape actor of that label or name as a USD layer
	 * (UShadewireLandscapeLibrary::ExportLandscapeUsd), at `-usd=<file>`, else `<out>/<label>.usdc`, at `-lod=`.
	 */
	int32 ExportLandscape(const FString& LevelPath, const FString& Name, const TMap<FString, FString>& Params)
	{
		UWorld* World = LoadLevel(LevelPath);
		if (!World)
		{
			return 1;
		}
		ALandscapeProxy* Landscape = nullptr;
		for (AActor* Actor : World->PersistentLevel->Actors)
		{
			ALandscapeProxy* Proxy = Cast<ALandscapeProxy>(Actor);
			if (Proxy && (Proxy->GetActorLabel() == Name || Proxy->GetName() == Name))
			{
				Landscape = Proxy;
				break;
			}
		}
		if (!Landscape)
		{
			UE_LOG(LogShadewire, Error, TEXT("No landscape %s in %s"), *Name, *LevelPath);
			return 1;
		}
		FString Path = Params.FindRef(TEXT("usd"));
		if (Path.IsEmpty())
		{
			const FString* Out = Params.Find(TEXT("out"));
			if (!Out)
			{
				UE_LOG(LogShadewire, Error, TEXT("-landscape needs -usd=<file> or -out=<dir>"));
				return 1;
			}
			Path = *Out / (Landscape->GetActorLabel() + TEXT(".usdc"));
		}
		Path = FPaths::ConvertRelativePathToFull(Path);
		const int32 Lod = FCString::Atoi(*Params.FindRef(TEXT("lod"), TEXT("0")));
		return UShadewireLandscapeLibrary::ExportLandscapeUsd(Landscape, Path, Lod) ? 0 : 1;
	}
}

int32 UShadewireExportCommandlet::Main(const FString& CommandLine)
{
	TArray<FString> Tokens;
	TArray<FString> Switches;
	TMap<FString, FString> Params;
	ParseCommandLine(*CommandLine, Tokens, Switches, Params);

	if (const FString* Landscape = Params.Find(TEXT("landscape")))
	{
		const FString* Level = Params.Find(TEXT("level"));
		if (!Level)
		{
			UE_LOG(LogShadewire, Error, TEXT("-landscape=<actor> needs -level=<level>"));
			return 1;
		}
		return ExportLandscape(*Level, *Landscape, Params);
	}

	const FString* Out = Params.Find(TEXT("out"));
	if (!Out)
	{
		UE_LOG(LogShadewire, Error, TEXT("-out=<dir> is required"));
		return 1;
	}
	FShadewireExportOptions Options;
	const FString Format = Params.FindRef(TEXT("format"), TEXT("json"));
	if (Format == TEXT("json"))
	{
		Options.Format = EShadewireFormat::Graph;
	}
	else if (Format == TEXT("mtlx"))
	{
		Options.Format = EShadewireFormat::MaterialX;
	}
	else if (Format == TEXT("mdl"))
	{
		Options.Format = EShadewireFormat::Mdl;
	}
	else
	{
		UE_LOG(LogShadewire, Error, TEXT("-format=%s: json, mtlx or mdl"), *Format);
		return 1;
	}
	Options.OutDir = FPaths::ConvertRelativePathToFull(*Out);
	Options.bTextures = !Switches.Contains(TEXT("notextures"));
	Options.bLobes = Switches.Contains(TEXT("lobes"));
	if (const FString* Layers = Params.Find(TEXT("layers")))
	{
		Options.LandscapeLayersDir = FPaths::ConvertRelativePathToFull(*Layers);
	}

	if (const FString* Level = Params.Find(TEXT("level")))
	{
		return ExportLevel(*Level, Options);
	}

	const TArray<UMaterialInterface*> Materials = FindMaterials(Params);
	if (Materials.Num() == 0)
	{
		UE_LOG(LogShadewire, Error, TEXT("No materials: pass -materials=<paths> or -folder=<content folder>"));
		return 1;
	}

	int32 Failures = 0;
	for (UMaterialInterface* Material : Materials)
	{
		const FShadewireExportResult Result = ShadewireExport(Material, Options);
		for (const FString& Warning : Result.Warnings)
		{
			UE_LOG(LogShadewire, Warning, TEXT("%s: %s"), *Material->GetName(), *Warning);
		}
		if (Result.bOk)
		{
			UE_LOG(LogShadewire, Display, TEXT("Wrote %s"), *Result.Path);
		}
		else
		{
			UE_LOG(LogShadewire, Error, TEXT("%s: %s"), *Material->GetName(), *Result.Error);
			++Failures;
		}
	}
	return Failures ? 1 : 0;
}
