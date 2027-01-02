# Loaded by CocoaPods after integrating the disposable Expo project.
project = Xcodeproj::Project.open('piqueld.xcodeproj')
app = project.targets.fetch(0)
tests = project.new_target(:ui_test_bundle, 'PiqueldUITests', :ios, '17.0')
tests.add_dependency(app)
tests.build_configurations.each do |config|
  config.build_settings.merge!(
    'PRODUCT_NAME' => '$(TARGET_NAME)',
    'PRODUCT_BUNDLE_IDENTIFIER' => 'dev.piqueld.mobile.uitests',
    'TEST_TARGET_NAME' => app.name,
    'GENERATE_INFOPLIST_FILE' => 'YES',
    'SWIFT_VERSION' => '5.0'
  )
end
group = project.new_group('UI Tests')
Dir['../test/ios/*.swift'].sort.each do |source|
  tests.source_build_phase.add_file_reference(group.new_file(source))
end
project.save

scheme = Xcodeproj::XCScheme.new
scheme.configure_with_targets(app, tests, launch_target: true)
scheme.test_action.build_configuration = 'Release'
scheme.save_as(project.path, tests.name)

# Install the network observer before Expo initializes the JS runtime.
path = 'piqueld/AppDelegate.swift'
source = File.read(path)
marker = 'let delegate = ReactNativeDelegate()'
raise "Missing Expo launch hook in #{path}" unless source.include?(marker)
File.write(path, source.sub(marker, "SampleNetwork.install()\n    #{marker}") +
  File.read('../test/ios/support/SampleNetwork.swift'))
