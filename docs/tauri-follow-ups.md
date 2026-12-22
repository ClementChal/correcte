# Suites de la revue Rust et Tauri

Ces tâches restent à faire après la migration vers Tauri. La revue porte sur la
branche `feat/tauri-ui` par rapport à `main`.

## 1. Sortir les opérations du presse-papiers du thread graphique

- [ ] Déplacer les lectures potentiellement bloquantes effectuées par la
  [commande Tauri](../src/ui/commands.rs) et lors d’une
  [réactivation](../src/ui.rs) vers un traitement hors du thread graphique,
  sans garder le verrou de `Desktop` pendant l’attente.
- [ ] Appliquer les résultats à la session active. Une lecture lente ne doit
  pas écraser un brouillon modifié depuis, ni le texte d’une activation plus
  récente. Garder les messages d’erreur localisés.
- [ ] Vérifier que la fenêtre reste réactive avec un propriétaire de sélection
  X11 lent, et tester le chemin normal, la réactivation et le copier-coller
  sous WebKitGTK et WebView2.

## 2. Unifier l’état de première mise en route

- [ ] Regrouper `ModelSetup` et `ModelView` dans la même variante
  `Runtime::Setup`. Supprimer le champ `Desktop.model` et les `expect`
  qui supposent aujourd’hui sa présence. Continuer à produire la vue IPC
  depuis cet état unique. Voir [`Runtime`](../src/ui.rs) et
  [`ModelSetup`](../src/ui/model_setup.rs).
- [ ] Couvrir les transitions attente, téléchargement, vérification, erreur,
  nouvelle tentative et passage à l’éditeur. Vérifier la visibilité de la
  progression et le focus du bouton de reprise.

## 3. Isoler la boucle d’événements desktop

- [ ] Extraire de [`ui::run`](../src/ui.rs) le polling des activations et des
  résultats du moteur, ainsi que l’arrêt de la boucle. Garder `run` comme
  point de composition de l’application Tauri.
- [ ] Préserver l’attente de `frontend_ready`, la limite d’un tick en attente
  et l’arrêt du moteur à la fermeture. Tester le démarrage, la réactivation
  et la fermeture pendant une correction.

## Vérification

La suite Linux comptait 66 tests réussis et 2 ignorés au moment de la revue.
`rustfmt` passait et Clippy signalait des avertissements avec
`clippy::pedantic`. La vérification croisée Windows depuis Linux était
bloquée par l’absence de `llvm-rc`. Les
[checks CI](../.github/CI.md) et la
[validation desktop](../packaging/windows/VALIDATION.md) servent de critères
pour les futurs changements.
