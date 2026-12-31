# caney_forms

[caney](https://github.com/Boriken-Dev/caney)'s host for forms described by
[guatiao](https://github.com/Boriken-Dev/guatiao). Pass the form's model to
`CaneyForm`, in a page or in the dialog of `showCaneyFormDialog`. See [the API](AGENTS.md) for the save
and dismissal contract.

```yaml
dependencies:
  caney:
    git:
      url: https://github.com/Boriken-Dev/caney.git
      ref: <commit>
  caney_forms:
    git:
      url: https://github.com/Boriken-Dev/caney.git
      ref: <same commit>
      path: packages/caney_forms
dependency_overrides:
  guatiao:
    git:
      url: https://github.com/Boriken-Dev/guatiao.git
      path: bindings/dart/guatiao
      ref: 0f8ef9acf2ef1baa42c2e353cda02d13a5797597
  guatiao_intake:
    git:
      url: https://github.com/Boriken-Dev/guatiao.git
      path: bindings/dart/guatiao_intake
      ref: 0f8ef9acf2ef1baa42c2e353cda02d13a5797597
```

An app needs the two overrides because guatiao_flutter refers to the
published bindings. Keep them at the package's guatiao_flutter commit.
The bindings' build hooks need Rust on native platforms. A web app loads
guatiao's WebAssembly module before making a model. The module and its
loading are the app's.
