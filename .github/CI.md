# CI et releases

La CI vérifie Correcte sur Linux et Windows, fabrique les paquets et teste leur
installation. La préparation d’une release ajoute une qualification avec le vrai
modèle IA et crée un brouillon GitHub Release. Sa publication reste manuelle.

## Déclencheurs

| Événement | Workflow | Résultat attendu |
| --- | --- | --- |
| Pull request | [CI](workflows/ci.yml), puis [Packages](workflows/packages.yml) | Contrôles natifs, paquets et tests d’installation sans téléchargement du modèle. |
| Push sur `main` | [CI](workflows/ci.yml) | Contrôles natifs ; le packaging n’est pas déclenché par ce chemin. |
| Lancement manuel de Packages | [Packages](workflows/packages.yml) | Paquets et tests ; `qualify` active la qualification IA et vaut `true` par défaut. |
| Push d’un tag `v*` | [Draft release](workflows/release.yml) | Vérification du tag, contrôles natifs, qualification et brouillon de release. |
| Lancement manuel de Draft release depuis `main` | [Draft release](workflows/release.yml) | Même parcours pour un tag existant fourni en paramètre. |

Le workflow de release accepte uniquement les tags `vMAJOR.MINOR.PATCH`, dont la
version correspond à `Cargo.toml` et dont le commit appartient à l’historique de
`main`. Un tag comme `v0.2.0-beta.1` ne passe donc pas cette validation.

## 1. Contrôler le code

### Vérifications rapides en local

Depuis la racine du dépôt, avant de pousser une modification de CI :

```bash
bash packaging/tests/ci-preflight.sh v0.1.2
```

Le précontrôle nécessite Bash, Git, jq, Python 3.11 ou plus récent, `dpkg-deb`,
`sha256sum` et Actionlint. Un outil requis absent provoque un échec explicite.
Sur GitHub, le job installe Actionlint 1.7.7 et vérifie l’empreinte de son archive.
En local, placer Actionlint dans le `PATH`, ou choisir son exécutable :

```bash
ACTIONLINT=/chemin/vers/actionlint bash packaging/tests/ci-preflight.sh v0.1.2
```

Le tag doit exister localement. Un autre commit peut être fourni, ou `HEAD` est
utilisé par défaut. Le contrôle travaille sur une archive Git propre de ce commit,
sans modifier les fichiers locaux. Il vérifie les versions Cargo, le tag fourni,
la syntaxe des scripts shell et les workflows avec Actionlint. Les tests appellent
directement les scripts de release : dépôts Git et paquets Debian réels dans des
dossiers temporaires, puis réponses API contrôlées pour les scénarios d’envoi.
Les cas couvrent notamment les empreintes invalides, le tag déplacé, la pagination,
les erreurs API et le refus de modifier une release publiée.

Ces contrôles ne compilent pas Correcte, ne téléchargent pas le modèle et
n’effectuent aucune écriture GitHub. Ils ne remplacent pas la compilation et les
tests natifs, ni une validation des permissions et de la visibilité des vrais
brouillons avec le token GitHub. Aucun shell n’est extrait du YAML et aucun
parseur maison n’essaie d’interpréter les expressions GitHub Actions.

### Contrôles sur GitHub

Le job `workflow-checks` valide les scripts de release depuis le commit du
workflow (`github.workflow_sha`). Les jobs applicatifs utilisent séparément
`source_sha`, lorsqu’il est fourni, pour tester le code exact de la release.
Cette séparation permet de relancer un ancien tag avec un workflow corrigé,
même si le tag ne contient pas les nouveaux tests de ce workflow.
Le précontrôle s’exécute avant les compilations : les jobs `debian` et `windows`
attendent sa réussite. Un défaut de ce contrôle ne consomme donc pas un build
natif complet avant d’être signalé.

Les jobs `debian` et `windows` de `ci.yml` tournent en parallèle :

- **Préparation** : récupération du code, installation des outils et restauration
  du cache des dépendances Cargo. Rust est fixé par `rust-toolchain.toml`.
- **Formatage** : `cargo fmt --check` refuse les écarts de présentation.
- **Tests** : `cargo test --locked` exécute les tests natifs de la plateforme.
- **Analyse** : Clippy refuse les avertissements avec `-D warnings`.
- **Compilation** : construction de l’application en mode release.

Linux utilise Debian 13 dans un conteneur. Windows utilise le runner
`windows-2022`, MSVC x64 et le runtime C lié statiquement. Deux tests Windows
supplémentaires vérifient la lecture de version d’un exécutable graphique et la
sélection du compilateur Inno Setup. Les erreurs des commandes natives arrêtent
l’étape PowerShell.

Sur une PR, `workflow-checks`, `debian` et `windows` doivent réussir avant le lancement de Packages.

## 2. Construire et préparer les fichiers

Les jobs `debian-build` et `windows-build` de `packages.yml` construisent
indépendamment l’application et le moteur `llama-server`. La révision du moteur
est fixée dans [engine-revision.txt](../packaging/engine-revision.txt).

Chaque plateforme sépare les responsabilités :

| Étape | Linux | Windows | Responsabilité |
| --- | --- | --- | --- |
| Build | [build.sh](../packaging/linux/build.sh) | [build.ps1](../packaging/windows/build.ps1) | Compiler l’application et le moteur CPU. |
| Stage | [stage.sh](../packaging/linux/stage.sh) | [stage.ps1](../packaging/windows/stage.ps1) | Rassembler exécutables, bibliothèques et licences, puis vérifier les versions. |
| Package | [package.sh](../packaging/linux/debian/package.sh) | [package-inno.ps1](../packaging/windows/package-inno.ps1) | Transformer les fichiers préparés en `.deb` ou en installeur Windows. |

Le staging Windows vérifie aussi les dépendances des exécutables, le manifeste
UTF-8 du moteur et les backends CPU. Il produit un bundle avec un inventaire des
DLL et un manifeste `bundle.json` contenant les versions et les empreintes des
fichiers. Ce bundle ne dépend pas d’Inno Setup.

Les licences de polices sont collectées automatiquement depuis
`ui/assets/fonts/*-LICENSE.txt`. Lors d’un changement de police, mettre à jour les
assets, les références Slint et les licences correspondantes, sans modifier les
scripts. Les noms de licences utilisent des lettres ASCII, chiffres, `_`, `.` ou
`-`. Le packaging exige au moins une licence, mais ne peut pas vérifier sa
compatibilité juridique avec une police.

## 3. Tester les paquets

Après la construction, les deux branches de validation tournent en parallèle.

### Debian : `debian-test`

[debian-smoke.sh](../packaging/tests/debian-smoke.sh) installe le `.deb` et ses
dépendances dans une image Debian jetable. Les vérifications du paquet installé
s’exécutent ensuite sans réseau : version de l’application, lancement du moteur
et présence du moteur dans le paquet.

### Windows : `windows-package`

Le job récupère le bundle, installe la version vérifiée d’Inno Setup et transmet
explicitement le chemin de son compilateur au packager.

- [windows-package-smoke.ps1](../packaging/tests/windows-package-smoke.ps1)
  vérifie le refus de bundles invalides, compile deux fois l’installeur et contrôle
  que le bundle source n’a pas changé.
- [windows-smoke.ps1](../packaging/tests/windows-smoke.ps1) installe le paquet
  dans un chemin contenant espaces et accents. Il vérifie les fichiers installés,
  l’enregistrement utilisateur, les raccourcis et les versions.
- Le même script teste les fichiers verrouillés, le nettoyage des anciennes DLL,
  la reprise après un nettoyage bloqué et la conservation des données utilisateur
  et du raccourci personnalisé. Il termine par la désinstallation.

Le scénario de mise à jour réinstalle la même version avec un ancien inventaire
de DLL simulé. Il ne valide pas à lui seul une migration entre deux releases
historiques distinctes.

## 4. Qualifier l’inférence locale

Avec `qualify: true`, chaque plateforme télécharge le modèle d’environ 2,1 Go
défini dans [model.env](../packaging/tests/model.env). Les tests vérifient sa
taille et son SHA-256 avant utilisation.

- **Linux** : test du moteur par socket Unix, puis correction du presse-papiers
  dans l’interface sous Xvfb et vérification de l’arrêt du moteur à la fermeture.
  Les conteneurs de test n’ont pas de réseau.
- **Windows** : test du moteur installé avec des chemins Unicode, authentification
  HTTP, chargement des DLL depuis l’installation et correction du texte témoin.
  Une règle de pare-feu bloque les connexions sortantes du moteur pendant ce test.

La PR omet cette qualification pour éviter le téléchargement systématique du
modèle. La préparation d’une release l’active obligatoirement.

## 5. Rassembler les livrables

`package-checksums` attend la réussite de `debian-test` et de `windows-package`.
Il vérifie la cohérence des versions, calcule `SHA256SUMS` et écrit
`build-info.txt` : version, commit, révision du moteur et état de qualification.

Les artefacts sont disponibles dans la page du run GitHub Actions :

| Artefact | Contenu |
| --- | --- |
| `debian-package` | Paquet `.deb`. |
| `windows-bundle` | Exécutables, DLL, licences et manifeste avant création de l’installeur. |
| `windows-installer` | `Correcte-Setup-<version>-x86_64.exe`. |
| `debian-smoke` | Journal des tests du paquet Debian. |
| `windows-smoke` | Journaux Inno Setup d’installation, de réinstallation et de désinstallation. |
| `release-files` | `.deb`, installeur Windows, `SHA256SUMS` et `build-info.txt`. |

Les journaux sont envoyés même après un échec si les fichiers ont déjà été créés.
Les étapes suivantes et les artefacts de succès peuvent manquer si un job échoue.

## 6. Préparer une release

La logique est dans `packaging/release/` et peut être appelée depuis n’importe
quel répertoire. Les workflows transmettent les paramètres ; ils gèrent les
permissions et les artefacts.

| Script | Arguments | Résultat |
| --- | --- | --- |
| `verify-tag.sh` | Tag, dépôt Git, SHA d’événement push facultatif | Vérifie tag, versions Cargo et appartenance à `origin/main` ; écrit `tag`, `sha`, `version` sur stdout. |
| `record-packages.sh` | Dossier des paquets, SHA applicatif, révision moteur, qualification `true` ou `false` | Vérifie les noms et versions ; écrit les empreintes et métadonnées dans ce dossier. |
| `prepare-draft.sh` | Dossier des paquets, tag, version, SHA applicatif | Vérifie fichiers et tag distant, puis crée ou complète le brouillon. Nécessite `GH_REPO` et `GH_TOKEN`. |

Les jobs de métadonnées et de brouillon récupèrent les outils au
`github.workflow_sha`. Le SHA de l’application est transmis séparément : le commit
des outils ne doit jamais être enregistré à sa place dans `build-info.txt`.
Les diagnostics des scripts vont sur stderr ; aucun script n’écrit lui-même dans
`GITHUB_OUTPUT`.

`release.yml` enchaîne quatre jobs :

1. **`verify-tag`** : vérifier le format du tag, sa version Cargo et son commit.
2. **`test-source`** : appeler la CI sur le commit exact du tag.
3. **`qualified-packages`** : fabriquer et qualifier les deux paquets sur ce commit.
4. **`draft`** : revérifier versions, commit et empreintes, puis créer ou mettre
   à jour le brouillon avec les quatre fichiers de `release-files`.

Une release déjà publiée n’est pas remplacée par ce workflow. Avant de publier
le brouillon, suivre la [checklist Windows](../packaging/windows/VALIDATION.md)
et les [vérifications desktop Linux](../packaging/README.md#check-the-desktop-workflow-in-a-vm).
Le succès de la CI ne remplace pas les essais de focus, raccourcis, presse-papiers,
DPI, IME et accessibilité sur un vrai bureau.

## Où intervenir en cas de changement ?

- **Déclencheurs, runners, dépendances entre jobs et artefacts** : les workflows.
- **Compilation et préparation du contenu distribué** : les scripts `build` et `stage`.
- **Format du paquet Debian ou comportement de l’installeur** : les packagers et
  [correcte.iss](../packaging/windows/inno/correcte.iss).
- **Contrôles du produit installé** : `packaging/tests/`.
- **Commandes de build local** : le [guide packaging](../packaging/README.md).

Pour diagnostiquer un échec, commencer par le premier job et la première étape
en erreur. Les jobs ignorés en aval sont généralement la conséquence de cet
échec. Consulter ensuite les journaux du run et les artefacts de test disponibles.
