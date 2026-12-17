#include "ShadewireExport.h"

#include "ShadewireGraphDump.h"

#include "Components/PrimitiveComponent.h"
#include "Components/RuntimeVirtualTextureComponent.h"
#include "HAL/FileManager.h"
#include "HAL/PlatformProcess.h"
#include "Interfaces/IPluginManager.h"
#include "LandscapeComponent.h"
#include "LandscapeProxy.h"
#include "Materials/MaterialInterface.h"
#include "Misc/FileHelper.h"
#include "Misc/Paths.h"
#include "Modules/ModuleManager.h"
#include "UObject/UObjectIterator.h"
#include "VT/RuntimeVirtualTexture.h"

#include "shadewire.h"

namespace
{
	void* LibraryHandle = nullptr;

	const TCHAR* LibraryFile()
	{
#if PLATFORM_WINDOWS
		return TEXT("shadewire_capi.dll");
#elif PLATFORM_MAC
		return TEXT("libshadewire_capi.dylib");
#else
		return TEXT("libshadewire_capi.so");
#endif
	}

	/** The error's message, freeing it. */
	FString TakeError(shadewire_error* Error)
	{
		if (!Error)
		{
			return TEXT("unknown error");
		}
		size_t Length = 0;
		const char* Message = shadewire_error_message(Error, &Length);
		FString Text = Message ? FString(FUTF8ToTCHAR(Message, (int32)Length)) : FString(TEXT("unknown error"));
		shadewire_error_free(Error);
		return Text;
	}

	/** Every string of `Strings`, freeing it. */
	void TakeStrings(shadewire_strings* Strings, TArray<FString>& Out)
	{
		for (size_t i = 0, n = shadewire_strings_count(Strings); i < n; ++i)
		{
			Out.Add(FString(UTF8_TO_TCHAR(shadewire_strings_get(Strings, i))));
		}
		shadewire_strings_free(Strings);
	}

	bool Save(const FString& Text, const FString& Path, FShadewireExportResult& Result)
	{
		Result.Path = Path;
		if (!FFileHelper::SaveStringToFile(Text, *Path, FFileHelper::EEncodingOptions::ForceUTF8WithoutBOM))
		{
			Result.Error = FString::Printf(TEXT("could not write %s"), *Path);
			return false;
		}
		return true;
	}
}

void ShadewireLoadLibrary()
{
	if (LibraryHandle)
	{
		return;
	}
	// The build copies the library into the plugin's Binaries/<platform>, packaged or not; beside this module is a
	// fallback for a library copied there by hand.
	if (TSharedPtr<IPlugin> Plugin = IPluginManager::Get().FindPlugin(TEXT("Shadewire")))
	{
		const FString Path = FPaths::Combine(Plugin->GetBaseDir(), TEXT("Binaries"), FPlatformProcess::GetBinariesSubdirectory(), LibraryFile());
		if (FPaths::FileExists(Path))
		{
			LibraryHandle = FPlatformProcess::GetDllHandle(*Path);
		}
	}
	const FString Module = FModuleManager::Get().GetModuleFilename(TEXT("ShadewireEditor"));
	if (!LibraryHandle && !Module.IsEmpty())
	{
		LibraryHandle = FPlatformProcess::GetDllHandle(*FPaths::Combine(FPaths::GetPath(Module), LibraryFile()));
	}
}

void ShadewireUnloadLibrary()
{
	if (LibraryHandle)
	{
		FPlatformProcess::FreeDllHandle(LibraryHandle);
		LibraryHandle = nullptr;
	}
}

bool ShadewireLibraryReady(FString& OutWhy)
{
	if (!LibraryHandle)
	{
		OutWhy = FString::Printf(TEXT("%s was not found in the plugin's binaries (run unreal/stage_library.py and rebuild)"), LibraryFile());
		return false;
	}
	const uint32 Version = shadewire_version();
	const uint32 Major = Version >> 16;
	const uint32 Minor = (Version >> 8) & 0xff;
	if (Major != SHADEWIRE_VERSION_MAJOR || Minor != SHADEWIRE_VERSION_MINOR)
	{
		OutWhy = FString::Printf(TEXT("the library is Shadewire %s, the plugin needs %d.%d"),
			UTF8_TO_TCHAR(shadewire_version_string()), SHADEWIRE_VERSION_MAJOR, SHADEWIRE_VERSION_MINOR);
		return false;
	}
	return true;
}

FShadewireVirtualTextureWriter ShadewireVirtualTextureWriter(const UPrimitiveComponent* Primitive, FString& OutWarning)
{
	FShadewireVirtualTextureWriter Writer;
	UWorld* World = Primitive ? Primitive->GetWorld() : nullptr;
	if (!World)
	{
		return Writer;
	}
	// The textures some volume of the world renders: a primitive's other textures are drawn nowhere.
	TSet<const URuntimeVirtualTexture*> Rendered;
	for (TObjectIterator<URuntimeVirtualTextureComponent> It; It; ++It)
	{
		if (It->GetWorld() == World && It->GetVirtualTexture())
		{
			Rendered.Add(It->GetVirtualTexture());
		}
	}
	const UEnum* Types = StaticEnum<ERuntimeVirtualTextureMaterialType>();
	for (const URuntimeVirtualTexture* Texture : Primitive->GetRuntimeVirtualTextures())
	{
		if (Texture && Rendered.Contains(Texture))
		{
			FShadewireVirtualTextureWrite Write;
			Write.Asset = Texture->GetPathName();
			Write.MaterialType = Types->GetNameStringByValue((int64)Texture->GetMaterialType());
			Writer.Writes.AddUnique(Write);
		}
	}
	Writer.Writes.Sort([](const FShadewireVirtualTextureWrite& A, const FShadewireVirtualTextureWrite& B) { return A.Asset < B.Asset; });
	const ULandscapeComponent* Component = Cast<ULandscapeComponent>(Primitive);
	const ALandscapeProxy* Proxy = Component ? Component->GetLandscapeProxy() : nullptr;
	if (Proxy && Writer.Writes.Num() > 0)
	{
		const FTransform Transform = Proxy->GetActorTransform();
		if (!Transform.GetRotation().IsIdentity(KINDA_SMALL_NUMBER))
		{
			OutWarning = FString::Printf(TEXT("%s is rotated: its virtual texture functions read texture coordinate 0 from the host"), *Proxy->GetName());
		}
		else
		{
			FShadewireLandscapeTransform Landscape;
			Landscape.Location = Transform.GetLocation();
			Landscape.QuadSize = FVector2D(Transform.GetScale3D().X, Transform.GetScale3D().Y);
			Writer.Landscape = Landscape;
		}
	}
	return Writer;
}

FString FShadewireDocumentNames::Name(const UMaterialInterface* Material, const FShadewireVirtualTextureWriter& Writer)
{
	if (const FEntry* Entry = Entries.FindByPredicate([&](const FEntry& E) { return E.Material == Material && E.Writer == Writer; }))
	{
		return Entry->Name;
	}
	FEntry& Entry = Entries.AddDefaulted_GetRef();
	Entry.Material = Material;
	Entry.Writer = Writer;
	Entry.Name = Material->GetName();
	if (Writer.Writes.Num() > 0)
	{
		Entry.Name += FString::Printf(TEXT("_vt%d"), ++Lists.FindOrAdd(Material));
	}
	return Entry.Name;
}

const TCHAR* ShadewireExtension(EShadewireFormat Format)
{
	switch (Format)
	{
	case EShadewireFormat::Graph: return TEXT("json");
	case EShadewireFormat::Mdl: return TEXT("mdl");
	default: return TEXT("mtlx");
	}
}

FShadewireExportResult ShadewireExport(UMaterialInterface* Material, const FShadewireExportOptions& Options)
{
	FShadewireExportResult Result;
	FShadewireDumpOptions DumpOptions;
	DumpOptions.DocumentDir = Options.OutDir;
	if (Options.bTextures)
	{
		DumpOptions.TexturesDir = Options.TexturesDir.IsEmpty() ? Options.OutDir / TEXT("textures") : Options.TexturesDir;
	}
	const FShadewireDump Dump = ShadewireDumpGraph({Material}, DumpOptions);
	Result.Warnings = Dump.Warnings;
	const FString BaseName = Options.BaseName.IsEmpty() ? Material->GetName() : Options.BaseName;
	const FString Path = Options.OutDir / FString::Printf(TEXT("%s.%s"), *BaseName, ShadewireExtension(Options.Format));

	if (Options.Format == EShadewireFormat::Graph)
	{
		Result.bOk = Save(Dump.Text, Path, Result);
		return Result;
	}
	FString Why;
	if (!ShadewireLibraryReady(Why))
	{
		Result.Error = Why;
		return Result;
	}

	const FTCHARToUTF8 Text(*Dump.Text);
	const FTCHARToUTF8 Name(*Material->GetName());
	shadewire_ir_options IrOptions;
	shadewire_ir_options_default(&IrOptions);
	// MaterialX keeps a legacy material's model and writes Substrate as its closure tree; MDL takes closure trees only.
	const char* Models[] = {"open_pbr_surface", "surface", "surface_unlit"};
	const char* Lobes[] = {"surface", "surface_unlit"};
	if (Options.Format == EShadewireFormat::Mdl || Options.bLobes)
	{
		IrOptions.models = Lobes;
		IrOptions.model_count = UE_ARRAY_COUNT(Lobes);
	}
	else
	{
		IrOptions.models = Models;
		IrOptions.model_count = UE_ARRAY_COUNT(Models);
	}

	// The landscape's paint layers as images beside the document.
	FString LandscapeText;
	const FString LayersFolder = BaseName + TEXT("_layers");
	if (!Options.LandscapeLayersDir.IsEmpty())
	{
		const FString Json = Options.LandscapeLayersDir / TEXT("landscape.json");
		if (!FFileHelper::LoadFileToString(LandscapeText, *Json))
		{
			Result.Error = FString::Printf(TEXT("no landscape layer export at %s"), *Json);
			return Result;
		}
		TArray<FString> Images;
		IFileManager::Get().FindFiles(Images, *(Options.LandscapeLayersDir / TEXT("*.png")), true, false);
		IFileManager::Get().MakeDirectory(*(Options.OutDir / LayersFolder), true);
		for (const FString& Image : Images)
		{
			if (IFileManager::Get().Copy(*(Options.OutDir / LayersFolder / Image), *(Options.LandscapeLayersDir / Image)) != COPY_OK)
			{
				Result.Error = FString::Printf(TEXT("could not copy %s"), *(Options.LandscapeLayersDir / Image));
				return Result;
			}
		}
		IFileManager::Get().Copy(*(Options.OutDir / LayersFolder / TEXT("landscape.json")), *Json);
	}
	const FTCHARToUTF8 Landscape(*LandscapeText);
	const FTCHARToUTF8 Folder(*LayersFolder);

	// MaterialX also ships what the primitives it is for draw into runtime virtual textures, one function per texture.
	// Each string as NUL-terminated UTF-8; an inner array keeps its bytes where they are when the outer one grows.
	TArray<TArray<ANSICHAR>> WriteText;
	auto AddUtf8 = [&WriteText](const FString& Value)
	{
		const FTCHARToUTF8 Converted(*Value);
		TArray<ANSICHAR>& Bytes = WriteText.AddDefaulted_GetRef();
		Bytes.Append(reinterpret_cast<const ANSICHAR*>(Converted.Get()), Converted.Length());
		Bytes.Add('\0');
	};
	TArray<shadewire_unreal_vt_write> Writes;
	if (Options.Format == EShadewireFormat::MaterialX)
	{
		for (const FShadewireVirtualTextureWrite& Write : Options.Writer.Writes)
		{
			AddUtf8(Write.Asset);
			AddUtf8(Write.MaterialType);
		}
		for (int32 i = 0; i + 1 < WriteText.Num(); i += 2)
		{
			Writes.Add({WriteText[i].GetData(), WriteText[i + 1].GetData()});
		}
	}
	shadewire_unreal_landscape LandscapeTransform;
	const bool bLandscapeTransform = Writes.Num() > 0 && Options.Writer.Landscape.IsSet();
	if (bLandscapeTransform)
	{
		const FShadewireLandscapeTransform& Transform = Options.Writer.Landscape.GetValue();
		LandscapeTransform.location[0] = Transform.Location.X;
		LandscapeTransform.location[1] = Transform.Location.Y;
		LandscapeTransform.location[2] = Transform.Location.Z;
		LandscapeTransform.quad_size[0] = Transform.QuadSize.X;
		LandscapeTransform.quad_size[1] = Transform.QuadSize.Y;
	}

	shadewire_ir* Ir = nullptr;
	shadewire_error* Error = nullptr;
	const shadewire_status Status = shadewire_unreal_to_ir_with(Text.Get(), Text.Length(), Name.Get(), &IrOptions, 0,
		LandscapeText.IsEmpty() ? nullptr : Landscape.Get(), Landscape.Length(), Folder.Get(),
		Writes.Num() ? Writes.GetData() : nullptr, (size_t)Writes.Num(), bLandscapeTransform ? &LandscapeTransform : nullptr,
		&Ir, &Error);
	if (Status != SHADEWIRE_OK)
	{
		Result.Error = TakeError(Error);
		return Result;
	}
	shadewire_strings* Warnings = nullptr;
	if (shadewire_ir_warnings(Ir, &Warnings, nullptr) == SHADEWIRE_OK)
	{
		TakeStrings(Warnings, Result.Warnings);
	}

	if (Options.Format == EShadewireFormat::MaterialX)
	{
		shadewire_document* Document = nullptr;
		if (shadewire_ir_to_mtlx(Ir, false, Name.Get(), &Document, &Error) != SHADEWIRE_OK)
		{
			Result.Error = TakeError(Error);
		}
		else
		{
			for (size_t i = 0, n = shadewire_document_warning_count(Document); i < n; ++i)
			{
				Result.Warnings.Add(FString(UTF8_TO_TCHAR(shadewire_document_warning(Document, i))));
			}
			size_t Length = 0;
			const char* Mtlx = shadewire_document_text(Document, &Length);
			const FString MtlxText = FString(FUTF8ToTCHAR(Mtlx, (int32)Length));
			const FString Marker = TEXT("<surfacematerial name=\"");
			const int32 At = MtlxText.Find(Marker);
			if (At != INDEX_NONE)
			{
				const int32 Start = At + Marker.Len();
				Result.DocumentName = MtlxText.Mid(Start, MtlxText.Find(TEXT("\""), ESearchCase::CaseSensitive, ESearchDir::FromStart, Start) - Start);
			}
			Result.bOk = Save(MtlxText, Path, Result);
			shadewire_document_free(Document);
		}
	}
	else
	{
		shadewire_compile_options CompileOptions;
		shadewire_compile_options_default(&CompileOptions);
		shadewire_target Target{SHADEWIRE_TARGET_MDL, 0};
		shadewire_compiled* Compiled = nullptr;
		if (shadewire_compile(Ir, Target, &CompileOptions, &Compiled, &Error) != SHADEWIRE_OK)
		{
			Result.Error = TakeError(Error);
		}
		else
		{
			size_t Length = 0;
			const char* Code = shadewire_compiled_code(Compiled, &Length);
			Result.bOk = Save(FString(FUTF8ToTCHAR(Code, (int32)Length)), Path, Result);
			shadewire_compiled_free(Compiled);
		}
	}
	shadewire_ir_free(Ir);
	return Result;
}
