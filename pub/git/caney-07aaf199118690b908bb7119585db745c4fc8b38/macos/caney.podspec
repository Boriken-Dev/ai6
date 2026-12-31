Pod::Spec.new do |s|
  s.name             = 'caney'
  s.version          = '0.0.1'
  s.summary          = 'Caney: passkeys through AuthenticationServices, files dropped and pasted, notices, and whether the person is there.'
  s.homepage         = 'https://github.com/Boriken-Dev/caney'
  s.license          = { :type => 'MPL-2.0', :file => '../LICENSE' }
  s.author           = { 'Boriken Dev' => 'contact@boriken.dev' }
  s.source           = { :path => '.' }
  s.source_files     = 'caney/Sources/caney/**/*'
  s.dependency 'FlutterMacOS'
  s.platform         = :osx, '12.0'
  s.swift_version    = '5.0'
end
