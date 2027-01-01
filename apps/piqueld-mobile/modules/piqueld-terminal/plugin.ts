import { withPodfile, type ConfigPlugin } from "expo/config-plugins";

const withSwiftTerm: ConfigPlugin = (config) =>
  withPodfile(config, (project) => {
    const marker = "  use_expo_modules!";
    const pod =
      "  pod 'SwiftTerm', :podspec => '../modules/piqueld-terminal/vendor/SwiftTerm.podspec'";
    const { contents } = project.modResults;
    if (!contents.includes(marker)) throw new Error("Missing Expo module setup in Podfile");
    if (!contents.includes(pod))
      project.modResults.contents = contents.replace(marker, marker + "\n" + pod);
    return project;
  });

export default withSwiftTerm;
