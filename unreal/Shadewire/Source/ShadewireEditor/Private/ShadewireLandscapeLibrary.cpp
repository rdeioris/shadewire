#include "ShadewireLandscapeLibrary.h"

#include "ShadewireExport.h"
#include "ShadewireJson.h"
#include "ShadewireMaterialExporterUsd.h"

#include "HAL/FileManager.h"
#include "LandscapeComponent.h"
#include "LandscapeDataAccess.h"
#include "LandscapeInfo.h"
#include "LandscapeLayerInfoObject.h"
#include "LandscapeProxy.h"
#include "Materials/MaterialInterface.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"
#include "UnrealUSDWrapper.h"
#include "USDConversionUtils.h"
#include "USDMemory.h"
#include "USDTypesConversion.h"
#include "UsdWrappers/UsdStage.h"

#if USE_USD_SDK
#include "USDIncludesStart.h"
#include "pxr/usd/sdf/path.h"
#include "pxr/usd/usd/references.h"
#include "pxr/usd/usd/stage.h"
#include "pxr/usd/usdGeom/mesh.h"
#include "pxr/usd/usdGeom/metrics.h"
#include "pxr/usd/usdGeom/primvarsAPI.h"
#include "pxr/usd/usdGeom/scope.h"
#include "pxr/usd/usdGeom/xform.h"
#include "pxr/usd/usdShade/material.h"
#include "pxr/usd/usdShade/materialBindingAPI.h"
#include "USDIncludesEnd.h"
#endif

#include UE_INLINE_GENERATED_CPP_BY_NAME(ShadewireLandscapeLibrary)

DEFINE_LOG_CATEGORY_STATIC(LogShadewireLandscape, Log, All);

namespace
{
	/** The geomprop a paint layer's weight is read as, named as `shadewire-unreal` names it: `landscape_layer_<name>`,
	 *  anything but ASCII letters, digits and `_` in the name made `_`. */
	FString LayerPrimvarName(const FString& Layer)
	{
		FString Name = Layer;
		for (TCHAR& C : Name.GetCharArray())
		{
			if (C != 0 && !(C < 128 && (FChar::IsAlnum(C) || C == TEXT('_'))))
			{
				C = TEXT('_');
			}
		}
		return TEXT("landscape_layer_") + Name;
	}

	/** Whether `Layer` is the landscape's visibility (holes) layer. */
	bool IsVisibilityLayer(const ULandscapeLayerInfoObject* Layer)
	{
		static const FName VisibilityName(TEXT("__LANDSCAPE_VISIBILITY__"));
		return Layer && (Layer == ALandscapeProxy::VisibilityLayer || Layer->GetLayerName() == VisibilityName);
	}

	/** One landscape component's mesh, in Unreal's terms, before it is written. */
	struct FComponentMesh
	{
		FString Name;
		int32 Verts = 0;
		TArray<FVector> Points;
		TArray<FVector> Normals;
		TArray<FVector2D> St;
		/** (primvar name, weight 0-255 per vertex) per painted layer. */
		TArray<TPair<FString, TArray<uint8>>> Layers;
		/** Per vertex, empty without a visibility layer. */
		TArray<uint8> Visibility;
		int32 Document = INDEX_NONE;
	};
}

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

bool UShadewireLandscapeLibrary::ExportLandscapeUsd(ALandscapeProxy* Landscape, const FString& FilePath, int32 Lod)
{
#if USE_USD_SDK
	TArray<ULandscapeComponent*> Components;
	if (Landscape)
	{
		for (ULandscapeComponent* Component : Landscape->LandscapeComponents)
		{
			if (Component)
			{
				Components.Add(Component);
			}
		}
	}
	if (Components.Num() == 0)
	{
		UE_LOG(LogShadewireLandscape, Error, TEXT("ExportLandscapeUsd: no landscape, or one without components"));
		return false;
	}
	Components.Sort([](const ULandscapeComponent& A, const ULandscapeComponent& B)
	{
		const FIntPoint BaseA = A.GetSectionBase();
		const FIntPoint BaseB = B.GetSectionBase();
		return BaseA.Y != BaseB.Y ? BaseA.Y < BaseB.Y : BaseA.X < BaseB.X;
	});
	// As Unreal's own mesh export clamps it: the last mip a subsection has.
	Lod = FMath::Clamp(Lod, 0, (int32)FMath::CeilLogTwo(Landscape->SubsectionSizeQuads + 1) - 1);
	const FString Dir = FPaths::GetPath(FPaths::ConvertRelativePathToFull(FilePath));
	IFileManager::Get().MakeDirectory(*Dir, true);
	bool bOk = true;

	// The documents: one per material and list of virtual textures, named as the level export names them.
	struct FDocument
	{
		UMaterialInterface* Material = nullptr;
		FShadewireVirtualTextureWriter Writer;
		FString Name;
		FString PrimName;
		bool bWritten = false;
	};
	TArray<FDocument> Documents;
	TArray<int32> ComponentDocuments;
	FShadewireDocumentNames Names;
	TSet<FString> Warned;
	for (ULandscapeComponent* Component : Components)
	{
		UMaterialInterface* Material = Component->GetLandscapeMaterial();
		FString Warning;
		const FShadewireVirtualTextureWriter Writer = ShadewireVirtualTextureWriter(Component, Warning);
		if (!Warning.IsEmpty() && !Warned.Contains(Warning))
		{
			Warned.Add(Warning);
			UE_LOG(LogShadewireLandscape, Warning, TEXT("%s"), *Warning);
		}
		if (!Material)
		{
			UE_LOG(LogShadewireLandscape, Warning, TEXT("%s has no material"), *Component->GetName());
			ComponentDocuments.Add(INDEX_NONE);
			continue;
		}
		const FString Name = Names.Name(Material, Writer);
		int32 Index = Documents.IndexOfByPredicate([&](const FDocument& D) { return D.Name == Name; });
		if (Index == INDEX_NONE)
		{
			Index = Documents.Num();
			FDocument& Document = Documents.AddDefaulted_GetRef();
			Document.Material = Material;
			Document.Writer = Writer;
			Document.Name = Name;
			Document.PrimName = UsdUtils::SanitizeUsdIdentifier(*Name);
		}
		ComponentDocuments.Add(Index);
	}
	for (FDocument& Document : Documents)
	{
		FString Error;
		Document.bWritten = ShadewireExportMaterialUsd(*Document.Material, Document.Writer, Dir / (Document.Name + TEXT(".usdc")),
			Dir / TEXT("Textures"), true, Error);
		if (Document.bWritten)
		{
			UE_LOG(LogShadewireLandscape, Display, TEXT("Wrote %s"), *(Dir / (Document.Name + TEXT(".mtlx"))));
		}
		else
		{
			UE_LOG(LogShadewireLandscape, Error, TEXT("%s: %s"), *Document.Name, *Error);
			bOk = false;
		}
	}

	UE::FUsdStage UsdStage = UnrealUSDWrapper::NewStage(*FilePath);
	if (!UsdStage)
	{
		UE_LOG(LogShadewireLandscape, Error, TEXT("ExportLandscapeUsd: could not create %s"), *FilePath);
		return false;
	}
	const FString RootName = UsdUtils::SanitizeUsdIdentifier(*Landscape->GetActorLabel());
	TArray<pxr::SdfPath> MaterialPaths;
	{
		FScopedUsdAllocs Allocs;
		pxr::UsdStageRefPtr Stage = UsdStage;
		pxr::UsdGeomSetStageUpAxis(Stage, pxr::UsdGeomTokens->z);
		pxr::UsdGeomSetStageMetersPerUnit(Stage, 0.01);
		const pxr::SdfPath Root = pxr::SdfPath::AbsoluteRootPath().AppendChild(pxr::TfToken(TCHAR_TO_UTF8(*RootName)));
		pxr::UsdGeomXform Xform = pxr::UsdGeomXform::Define(Stage, Root);
		Stage->SetDefaultPrim(Xform.GetPrim());
		const pxr::SdfPath Materials = Root.AppendChild(pxr::TfToken("Materials"));
		pxr::UsdGeomScope::Define(Stage, Materials);
		for (const FDocument& Document : Documents)
		{
			const pxr::SdfPath Path = Materials.AppendChild(pxr::TfToken(TCHAR_TO_UTF8(*Document.PrimName)));
			MaterialPaths.Add(Path);
			if (Document.bWritten)
			{
				pxr::UsdShadeMaterial Material = pxr::UsdShadeMaterial::Define(Stage, Path);
				Material.GetPrim().GetReferences().AddReference(TCHAR_TO_UTF8(*(TEXT("./") + Document.Name + TEXT(".usdc"))));
			}
		}
	}

	const FTransform LandscapeTransform = Landscape->GetActorTransform();
	int32 Faces = 0;
	for (int32 ComponentIndex = 0; ComponentIndex < Components.Num(); ++ComponentIndex)
	{
		ULandscapeComponent* Component = Components[ComponentIndex];
		FComponentMesh Mesh;
		Mesh.Name = UsdUtils::SanitizeUsdIdentifier(*Component->GetName());
		Mesh.Document = ComponentDocuments[ComponentIndex];
		{
			// The final height and weight maps, not an edit layer's.
			FLandscapeComponentDataInterface Data(Component, Lod, false);
			if (!Data.GetRawHeightData())
			{
				UE_LOG(LogShadewireLandscape, Error, TEXT("%s has no height data at LOD %d"), *Component->GetName(), Lod);
				bOk = false;
				continue;
			}
			const int32 Verts = Data.GetComponentSizeVerts();
			Mesh.Verts = Verts;
			Mesh.Points.SetNum(Verts * Verts);
			Mesh.Normals.SetNum(Verts * Verts);
			Mesh.St.SetNum(Verts * Verts);
			for (int32 Y = 0; Y < Verts; ++Y)
			{
				for (int32 X = 0; X < Verts; ++X)
				{
					const int32 Index = Y * Verts + X;
					FVector TangentX, TangentY, Normal;
					Data.GetWorldPositionTangents(X, Y, Mesh.Points[Index], TangentX, TangentY, Normal);
					Mesh.Normals[Index] = Normal;
					// Texture coordinate 0 of a landscape: the vertex in the landscape actor's space, in quads.
					const FVector Quads = LandscapeTransform.InverseTransformPosition(Mesh.Points[Index]);
					Mesh.St[Index] = FVector2D(Quads.X, Quads.Y);
				}
			}
			for (const FWeightmapLayerAllocationInfo& Allocation : Component->GetWeightmapLayerAllocations(false))
			{
				ULandscapeLayerInfoObject* Layer = Allocation.LayerInfo;
				TArray<uint8> Weights;
				if (!Layer || !Data.GetWeightmapTextureData(Layer, Weights, false, true) || Weights.Num() != Verts * Verts)
				{
					continue;
				}
				if (IsVisibilityLayer(Layer))
				{
					Mesh.Visibility = MoveTemp(Weights);
				}
				else
				{
					Mesh.Layers.Emplace(LayerPrimvarName(Layer->GetLayerName().ToString()), MoveTemp(Weights));
				}
			}
		}

		FScopedUsdAllocs Allocs;
		pxr::UsdStageRefPtr Stage = UsdStage;
		const FUsdStageInfo StageInfo(Stage);
		const int32 Verts = Mesh.Verts;
		const int32 Count = Verts * Verts;
		pxr::VtArray<pxr::GfVec3f> Points(Count);
		pxr::VtArray<pxr::GfVec3f> Normals(Count);
		pxr::VtArray<pxr::GfVec2f> St(Count);
		for (int32 Index = 0; Index < Count; ++Index)
		{
			Points[Index] = UnrealToUsd::ConvertVectorFloat(StageInfo, Mesh.Points[Index]);
			Normals[Index] = UnrealToUsd::ConvertVectorFloat(StageInfo, Mesh.Normals[Index]).GetNormalized();
			// Flipped to Shadewire's (and USD's) V, as Unreal's USD export flips its texture coordinates.
			St[Index] = pxr::GfVec2f((float)Mesh.St[Index].X, 1.0f - (float)Mesh.St[Index].Y);
		}
		// Unreal's split of a quad: its corners (0, 0), (0, 1), (1, 1), (1, 0), as triangles 0 1 2 and 0 2 3. USD's
		// right-handed winding of the Y-flipped points is the same order.
		const uint8 Hidden = (uint8)FMath::CeilToInt(LANDSCAPE_VISIBILITY_THRESHOLD * 255.0f);
		pxr::VtArray<int> FaceCounts;
		pxr::VtArray<int> FaceIndices;
		FaceCounts.reserve((Verts - 1) * (Verts - 1) * 2);
		FaceIndices.reserve((Verts - 1) * (Verts - 1) * 6);
		for (int32 Y = 0; Y + 1 < Verts; ++Y)
		{
			for (int32 X = 0; X + 1 < Verts; ++X)
			{
				const int Corners[4] = {Y * Verts + X, (Y + 1) * Verts + X, (Y + 1) * Verts + X + 1, Y * Verts + X + 1};
				const int Triangles[2][3] = {{0, 1, 2}, {0, 2, 3}};
				for (const int (&Triangle)[3] : Triangles)
				{
					bool bHidden = false;
					for (int Corner : Triangle)
					{
						bHidden |= Mesh.Visibility.Num() > 0 && Mesh.Visibility[Corners[Corner]] >= Hidden;
					}
					if (bHidden)
					{
						continue;
					}
					FaceCounts.push_back(3);
					for (int Corner : Triangle)
					{
						FaceIndices.push_back(Corners[Corner]);
					}
				}
			}
		}
		Faces += (int32)FaceCounts.size();

		const pxr::SdfPath Root = Stage->GetDefaultPrim().GetPath();
		pxr::UsdGeomMesh UsdMesh = pxr::UsdGeomMesh::Define(Stage, Root.AppendChild(pxr::TfToken(TCHAR_TO_UTF8(*Mesh.Name))));
		UsdMesh.CreatePointsAttr().Set(Points);
		UsdMesh.CreateFaceVertexCountsAttr().Set(FaceCounts);
		UsdMesh.CreateFaceVertexIndicesAttr().Set(FaceIndices);
		UsdMesh.CreateNormalsAttr().Set(Normals);
		UsdMesh.SetNormalsInterpolation(pxr::UsdGeomTokens->vertex);
		// Authored normals are used as they are only without subdivision.
		UsdMesh.CreateSubdivisionSchemeAttr().Set(pxr::UsdGeomTokens->none);
		pxr::VtArray<pxr::GfVec3f> Extent;
		if (pxr::UsdGeomPointBased::ComputeExtent(Points, &Extent))
		{
			UsdMesh.CreateExtentAttr().Set(Extent);
		}
		pxr::UsdGeomPrimvarsAPI Primvars(UsdMesh.GetPrim());
		Primvars.CreatePrimvar(pxr::TfToken("st"), pxr::SdfValueTypeNames->TexCoord2fArray, pxr::UsdGeomTokens->vertex).Set(St);
		for (const TPair<FString, TArray<uint8>>& Layer : Mesh.Layers)
		{
			pxr::VtArray<float> Weights(Count);
			for (int32 Index = 0; Index < Count; ++Index)
			{
				Weights[Index] = Layer.Value[Index] / 255.0f;
			}
			Primvars.CreatePrimvar(pxr::TfToken(TCHAR_TO_UTF8(*Layer.Key)), pxr::SdfValueTypeNames->FloatArray, pxr::UsdGeomTokens->vertex).Set(Weights);
		}
		if (Mesh.Document != INDEX_NONE && Documents[Mesh.Document].bWritten)
		{
			pxr::UsdShadeMaterialBindingAPI::Apply(UsdMesh.GetPrim()).Bind(pxr::UsdShadeMaterial(Stage->GetPrimAtPath(MaterialPaths[Mesh.Document])));
		}
	}

	UsdStage.GetRootLayer().Save();
	UE_LOG(LogShadewireLandscape, Display, TEXT("Wrote %s: %d components at LOD %d, %d triangles, %d documents"),
		*FilePath, Components.Num(), Lod, Faces, Documents.Num());
	return bOk;
#else
	UE_LOG(LogShadewireLandscape, Error, TEXT("ExportLandscapeUsd: this editor has no USD SDK"));
	return false;
#endif
}
