// The Shadewire editor module: dumps material graphs and exports them through the Shadewire library.

using UnrealBuildTool;

public class ShadewireEditor : ModuleRules
{
	public ShadewireEditor(ReadOnlyTargetRules Target) : base(Target)
	{
		PCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;
		PrivateDependencyModuleNames.AddRange(new string[] {
			"Core",
			"CoreUObject",
			"Engine",
			"RenderCore",
			"UnrealEd",
			"AssetRegistry",
			"ImageCore",
			"TextureCompressor",
			"Projects",
			"Slate",
			"SlateCore",
			"ToolMenus",
			"ContentBrowser",
			"DesktopPlatform",
			"MessageLog",
			"DeveloperSettings",
			"ShadewireLibrary",
			// USD export: the material exporters the level export picks.
			"UnrealUSDWrapper",
			"USDClasses",
			"USDUtilities",
			"USDExporter",
			"MaterialBaking",
			"RHI",
			// Landscape layer export: the paint layers a landscape material reads.
			"Landscape",
			"LandscapeEditor",
		});
		UnrealBuildTool.Rules.UnrealUSDWrapper.CheckAndSetupUsdSdk(Target, this);
	}
}
