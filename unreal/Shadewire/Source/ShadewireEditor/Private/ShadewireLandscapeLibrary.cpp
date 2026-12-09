#include "ShadewireLandscapeLibrary.h"

#include "ShadewireJson.h"

#include "LandscapeComponent.h"
#include "LandscapeInfo.h"
#include "LandscapeLayerInfoObject.h"
#include "LandscapeProxy.h"
#include "Materials/MaterialInterface.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"

#include UE_INLINE_GENERATED_CPP_BY_NAME(ShadewireLandscapeLibrary)

DEFINE_LOG_CATEGORY_STATIC(LogShadewireLandscape, Log, All);

bool UShadewireLandscapeLibrary::ExportLandscapeLayers(ALandscapeProxy* Landscape, const FString& Folder)
{
	ULandscapeInfo* Info = Landscape ? Landscape->GetLandscapeInfo() : nullptr;
	FIntRect Extent;
	if (!Info || !Info->GetLandscapeExtent(Extent))
	{
		UE_LOG(LogShadewireLandscape, Error, TEXT("ExportLandscapeLayers: no landscape, or one without an extent"));
		return false;
	}
	IFileManager::Get().MakeDirectory(*Folder, true);

	FShadewireJson Json;
	Json.BeginObject();
	Json.Key(TEXT("format"));
	Json.String(TEXT("shadewire-unreal-landscape"));
	Json.Key(TEXT("version"));
	Json.Int(1);
	Json.Key(TEXT("landscape"));
	Json.String(Landscape->GetPathName());
	const FTransform Transform = Landscape->GetActorTransform();
	const FVector Location = Transform.GetLocation();
	const FRotator Rotation = Transform.Rotator();
	const FVector Scale = Transform.GetScale3D();
	Json.Key(TEXT("location"));
	Json.BeginArray(true);
	Json.Double(Location.X);
	Json.Double(Location.Y);
	Json.Double(Location.Z);
	Json.EndArray();
	Json.Key(TEXT("rotation"));
	Json.BeginArray(true);
	Json.Double(Rotation.Pitch);
	Json.Double(Rotation.Yaw);
	Json.Double(Rotation.Roll);
	Json.EndArray();
	Json.Key(TEXT("scale"));
	Json.BeginArray(true);
	Json.Double(Scale.X);
	Json.Double(Scale.Y);
	Json.Double(Scale.Z);
	Json.EndArray();
	Json.Key(TEXT("extent"));
	Json.BeginArray(true);
	Json.Int(Extent.Min.X);
	Json.Int(Extent.Min.Y);
	Json.Int(Extent.Max.X);
	Json.Int(Extent.Max.Y);
	Json.EndArray();
	Json.Key(TEXT("size"));
	Json.BeginArray(true);
	Json.Int(Extent.Width() + 1);
	Json.Int(Extent.Height() + 1);
	Json.EndArray();

	// The components whose material is not the landscape's: per material, their first vertices.
	UMaterialInterface* Base = Landscape->GetLandscapeMaterial();
	TMap<UMaterialInterface*, TArray<FIntPoint>> Overrides;
	for (const auto& Pair : Info->XYtoComponentMap)
	{
		UMaterialInterface* Material = Pair.Value ? Pair.Value->GetLandscapeMaterial() : nullptr;
		if (Material && Material != Base)
		{
			Overrides.FindOrAdd(Material).Add(Pair.Value->GetSectionBase());
		}
	}
	Json.Key(TEXT("component_quads"));
	Json.Int(Info->ComponentSizeQuads);
	Json.Key(TEXT("overrides"));
	Json.BeginArray();
	for (auto& Pair : Overrides)
	{
		Pair.Value.Sort([](const FIntPoint& A, const FIntPoint& B) { return A.Y != B.Y ? A.Y < B.Y : A.X < B.X; });
		Json.BeginObject();
		Json.Key(TEXT("material"));
		Json.String(Pair.Key->GetName());
		Json.Key(TEXT("components"));
		Json.BeginArray(true);
		for (const FIntPoint& Point : Pair.Value)
		{
			Json.BeginArray(true);
			Json.Int(Point.X);
			Json.Int(Point.Y);
			Json.EndArray();
		}
		Json.EndArray();
		Json.EndObject();
	}
	Json.EndArray();

	Json.Key(TEXT("layers"));
	Json.BeginArray();
	bool bOk = true;
	for (const FLandscapeInfoLayerSettings& Layer : Info->Layers)
	{
		if (!Layer.LayerInfoObj)
		{
			continue;
		}
		const FString Name = Layer.GetLayerName().ToString();
		const FString File = Name.Replace(TEXT(" "), TEXT("_")) + TEXT(".png");
		const FString Path = FPaths::Combine(Folder, File);
		Info->ExportLayer(Layer.LayerInfoObj, Path, Extent);
		const bool bWritten = IFileManager::Get().FileExists(*Path);
		bOk &= bWritten;
		UE_LOG(LogShadewireLandscape, Display, TEXT("Layer %s: %s"), *Name, bWritten ? *Path : TEXT("not written"));
		Json.BeginObject();
		Json.Key(TEXT("name"));
		Json.String(Name);
		Json.Key(TEXT("file"));
		Json.String(File);
		Json.EndObject();
	}
	Json.EndArray();
	Json.EndObject();
	bOk &= FFileHelper::SaveStringToFile(Json.Text(), *FPaths::Combine(Folder, TEXT("landscape.json")));
	return bOk;
}
