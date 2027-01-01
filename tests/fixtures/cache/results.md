# Cache du prompt au redémarrage

Mesure Linux avec le paquet local llama-server 1.1.0-dev (build 12916, `e5cd6e34b`) et Qwen2.5 3B Instruct Q4_K_M sur Intel Core i7-1280P. Le banc utilise le mode Auto, un contexte de 4 096 tokens, un seul slot et le prompt français livré. Deux messages synthétiques distincts sont corrigés à température zéro. Chaque réponse doit correspondre au résultat attendu après suppression des espaces en bordure.

## Reproduction sur Linux x86-64

```sh
CORRECTE_BENCH_MODEL=/absolute/path/to/model.gguf \
CORRECTE_BENCH_ENGINE=/usr/lib/correcte/llama-server \
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER='env -u LD_LIBRARY_PATH' \
cargo test --release --locked benchmark_prompt_cache -- --ignored --nocapture
```

Cargo ajoute `LD_LIBRARY_PATH` aux processus de test. Le runner retire cette variable du processus de test afin d'exercer les conditions de résolution des bibliothèques du paquet installé. La persistance se désactive lorsque l'environnement du lanceur peut rediriger cette résolution. Laisser également `LD_PRELOAD` et `LD_AUDIT` vides.

Le banc alterne l'ordre des mesures à froid et après restauration. Chaque restauration utilise un nouveau serveur et une entrée privée créée juste avant via le chemin de préparation normal, avec le message factice de l'application. Le test appelle les mêmes opérations de lecture et de restauration pour les chronométrer individuellement. La correction à chaud utilise le serveur du scénario à froid, avec l'autre message. Les sorties de chronométrage sont en millisecondes.

## Mesures

Chaque cellule donne la médiane et le p95, calculé par rang le plus proche. Les quatre scénarios comptent 20 répétitions. Pour les deux premières lignes de la création, le premier démarrage est présenté séparément et les statistiques portent sur les 19 suivants.

| Étape (ms) | Sans cache | Création | Serveur chaud | Redémarrage avec restauration |
| --- | ---: | ---: | ---: | ---: |
| Lancement du processus | 0,40 / 0,44 | 0,56 / 0,63 | — | 0,57 / 0,69 |
| Serveur prêt (sonde) | 1230,31 / 1268,93 | 1229,65 / 1233,73 | — | 1230,58 / 1232,96 |
| Préchauffage et publication du slot | — | 1564,10 / 1585,45 | — | — |
| Validation et lecture vers le staging | — | — | — | 11,01 / 16,46 |
| Chargement du staging dans le slot | — | — | — | 20,74 / 20,83 |
| Restauration complète | — | — | — | 31,70 / 40,30 |
| Correction disponible depuis le lancement | 1230,33 / 1268,94 | 2793,92 / 2817,04 | — | 1262,80 / 1288,51 |
| Évaluation du prompt | 1519,78 / 1523,99 | — | 184,59 / 186,17 | 181,21 / 183,72 |
| Génération | 193,88 / 208,40 | — | 192,13 / 209,90 | 194,21 / 209,02 |
| Requête de correction | 1732,84 / 1755,36 | — | 402,74 / 424,43 | 393,17 / 404,21 |
| Lancement à première réponse | 2943,16 / 3001,81 | — | — | 1649,65 / 1704,40 |

Au premier lancement de la série, la création du processus prend 0,59 ms et le moteur est prêt en 1 229,83 ms. Le scénario chaud réutilise un processus déjà lancé. L'entrée de cache contient 305 tokens. Les requêtes réutilisent toutes 299 tokens après restauration, avec 13 ou 14 tokens réévalués sur 312 ou 313. Les demandes à froid réévaluent tout le prompt. Les demandes à chaud réutilisent aussi 299 tokens. Les 60 corrections ont retourné le texte attendu.

La restauration économise une médiane de 1 307,31 ms sur les 20 paires (de 1 149,53 à 1 458,27 ms). La médiane du lancement à la première réponse passe de 2 943,16 ms à froid à 1 649,65 ms après restauration, soit une baisse de 43,9 %. La correction devient disponible plus tard avec la restauration qu'en l'absence de cache. Le résultat arrive plus tôt grâce au travail évité pendant l'évaluation du prompt.

## Affichage

Un essai distinct sur l'interface Tauri a observé un premier affichage à 235 ms. Un faux moteur a bloqué la restauration pendant cinq secondes. Pendant cette attente, l'éditeur restait utilisable et le raccourci de correction ne lançait aucune requête. Après disponibilité, le raccourci a soumis une seule fois le dernier brouillon. Une fermeture par Échap pendant une restauration bloquée a abouti dans le budget d'observation de 1,5 s, sans requête de correction. L'essai d'affichage utilise un faux moteur et son échantillon unique est distinct des mesures avec Qwen.

## Limites

Les fichiers de slot et de staging étaient sur tmpfs pendant la mesure. Le modèle était sur ext4 et les caches système n'ont pas été vidés. La mesure couvre le redémarrage du processus avec le modèle déjà présent localement. Le débit mesuré ne caractérise pas un cache persistant sur disque après un redémarrage de la machine. Un disque froid ou un autre moteur, modèle ou backend peuvent produire des délais différents.

## Vérification après la revue finale

Sur le commit `d16e6eb`, une nouvelle série de 20 paires a confirmé 299 tokens réutilisés et 60 réponses attendues. La médiane entre lancement et réponse passe de 2 955,05 à 1 653,02 ms. La restauration complète prend 33,87 ms en médiane et 36,11 ms au p95. La compilation du paquet Debian a brièvement partagé la machine pendant cette série.

Échantillonnage Linux de `VmHWM` toutes les 250 ms, hors essai du paquet. Le maximum observé du serveur est de 2 496 024 Kio sur 20 processus sans persistance, et de 2 496 032 Kio sur 38 processus observés avec persistance. Ces chiffres couvrent la mémoire résidente du serveur et excluent la mémoire du GPU et de l’interface.

Le paquet Debian construit et extrait dans un répertoire temporaire a corrigé une phrase via le moteur empaqueté dans un espace réseau isolé. Dans cet espace de noms, la racine apparaît sous l’UID 65534 et le contrôle de propriété désactive la persistance. La restauration avec le moteur Linux réel est donc couverte par le benchmark distinct. La compilation croisée et Clippy Windows passent. L’exécution native Windows reste à vérifier.
