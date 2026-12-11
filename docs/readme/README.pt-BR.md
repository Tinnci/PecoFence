<p align="center">
  <img src="../assets/hero-pt-BR.png" alt="PecoFence — Uma área de trabalho mais tranquila. Tudo ao seu alcance. Três grupos reais na área de trabalho com fundo de vidro." width="1280">
</p>

https://github.com/user-attachments/assets/6320cf28-a791-4720-9659-b4575df021a0

<p align="center">
  <strong>Uma alternativa gratuita e de código aberto ao Stardock Fences para Windows 11.</strong><br>
  Organize seus arquivos em painéis de vidro. Traga-os por cima de qualquer aplicativo com um atalho.
</p>

<p align="center">
  <a href="#baixe-o-pecofence"><strong>Baixe o PecoFence →</strong></a>
  &nbsp;·&nbsp; <a href="#veja-em-ação">Veja em ação</a>
  &nbsp;·&nbsp; <a href="../README.md">Documentação</a>
</p>

<p align="center">
  <a href="../../README.md">English</a>
  &nbsp;·&nbsp; <a href="README.zh-CN.md">简体中文</a>
  &nbsp;·&nbsp; <a href="README.zh-TW.md">繁體中文</a>
  &nbsp;·&nbsp; <a href="README.ja.md">日本語</a>
  &nbsp;·&nbsp; <a href="README.ko.md">한국어</a>
  &nbsp;·&nbsp; <a href="README.de.md">Deutsch</a>
  &nbsp;·&nbsp; <a href="README.fr.md">Français</a>
  &nbsp;·&nbsp; <a href="README.es.md">Español</a>
  &nbsp;·&nbsp; <strong>Português (Brasil)</strong>
  &nbsp;·&nbsp; <a href="README.ru.md">Русский</a>
</p>

---

## Dê um lugar a cada coisa

Projetos, capturas de tela, coisas para ler depois: cada uma em seu próprio grupo, organizada
do jeito que você trabalha. O PecoFence adiciona só a estrutura necessária para a sua área de
trabalho voltar a ser útil.

| **Agrupe seu trabalho** | **Pastas sempre à mão** | **Libere espaço** |
| :--- | :--- | :--- |
| Crie um grupo para cada projeto. Arraste, redimensione e encaixe no lugar. | Coloque uma pasta ao vivo na área de trabalho. Navegue pelas subpastas e veja as mudanças na hora. | Clique duas vezes na área de trabalho para ocultar os grupos. Clique duas vezes de novo para trazê-los de volta. |

## Veja em ação

### Uma janela. Vários espaços de trabalho.

Mantenha grupos relacionados juntos como abas. Passe de Work para Art com um clique
e arraste uma aba para fora quando precisar de mais espaço.

![Alternando entre Work e Art e depois separando uma aba em um grupo independente.](../assets/tabs.gif)

### Sua área de trabalho a um atalho de distância.

Pressione **Ctrl + Alt + Espaço** para trazer seus grupos por cima do aplicativo atual.
Pegue o que precisa e pressione **Esc** para voltar.

![A visualização rápida traz os grupos por cima de um aplicativo; Esc volta ao aplicativo.](../assets/peek.gif)

<sub>Gravado no PecoFence com arquivos de demonstração e o tema Fluent. Os GIFs repetem automaticamente.</sub>

## Pequenos detalhes que fazem diferença no dia a dia

| Experiência | O que você ganha |
| :--- | :--- |
| **Menos arrumação** | Regras por tipo de arquivo, extensão, nome, curinga, destino do atalho, horário e tamanho. Arquivos novos encontram seu grupo sozinhos. |
| **Vidro que combina com sua área de trabalho** | Temas Fluent e Liquid Glass, modos claro e escuro, cor por grupo, opacidade e cor dos ícones. |
| **Arquivos do jeito que você conhece** | Menus de contexto do Explorador de Arquivos, arrastar e soltar, copiar e colar, seleção múltipla, miniaturas e exibição em ícones, lista ou detalhes. |
| **Espaço quando você precisa** | Recolha um grupo até o título. Passe o mouse para expandir. Bloqueie um layout que você gostou. |
| **Um caminho de volta** | Instantâneos de layout, backups diários, importação e exportação da configuração e troca entre monitores. |
| **Configurações nativas** | A Configuração agora usa controles WinUI 3 nativos hospedados pelo Reactor, com cinco páginas de tarefas e treze formulários de condições de regras. Os testes headless e um tour sintético do WinUI, incluindo fechar e reabrir, passaram; isso não comprova paridade funcional nem aceitação da versão. A distribuição escolhida inclui o Windows App SDK Runtime 2.5.1 autocontido, sem instalação separada, e exclui o WebView2 (a verificação do pacote final está pendente). O Runtime aumenta o pacote e o uso de recursos. Não se afirma melhoria de tamanho ou inicialização. |

As regras de organização automática mantêm os arquivos onde eles estão. As movimentações
que você mesmo inicia funcionam como no Explorador de Arquivos.

[Conheça a lista completa de recursos →](../FEATURES.md)

## Fala a sua língua

**Português (Brasil) · English · 简体中文 · 繁體中文 · 日本語**  
**한국어 · Deutsch · Français · Español · Русский**

Os dez idiomas da interface vêm incluídos e funcionam offline. Seus nomes de arquivos e nomes
personalizados são preservados. O seletor de idioma e os formulários localizados da Configuração nativa estão implementados; ainda faltam a aceitação visual, de acessibilidade e de todas as combinações de idioma/DPI.

## Baixe o PecoFence

Esta é a edição mantida de forma independente em [Tinnci/PecoFence](https://github.com/Tinnci/PecoFence).
Seus canais da Microsoft Store e do winget não estão configurados; ainda não há Releases publicadas.
Confira as [Releases](https://github.com/Tinnci/PecoFence/releases) ou os
[artefatos de CI](https://github.com/Tinnci/PecoFence/actions) deste repositório para ver as compilações disponíveis,
ou compile a partir do código-fonte conforme as instruções abaixo.

1. Quando uma compilação portátil estiver disponível, baixe `pecofence-<versão>-x64.zip` das Releases ou dos artefatos de CI deste repositório.
2. Extraia o **ZIP inteiro** para uma pasta e execute `pecofence.exe`.
3. Comece a organizar. Clique com o botão direito no ícone da bandeja sempre que precisar
   das Configurações ou quiser sair.

**Windows 11 x64 · ZIP portátil · Sem conta · Licença Apache 2.0**

Na primeira execução são criados os grupos Programas, Pastas, Arquivos e documentos e
Área de trabalho no idioma escolhido. Os ícones da área de trabalho do Windows voltam
a aparecer quando você sai.

<details>
<summary><strong>Requisitos, configuração e algumas observações úteis</strong></summary>

- Feito para o Windows 11 22H2 ou mais recente. A maior parte dos testes nativos foi no 25H2;
  a matriz completa de versões antigas e configurações com vários monitores ainda está em andamento.
- A Configuração já tem cinco páginas de tarefas nativas com Reactor/WinUI 3. Os testes headless e
  um tour sintético do WinUI, incluindo fechar e reabrir, passaram; isso não comprova paridade
  funcional nem aceitação da versão. Teclado, UI Automation/Narrador, alto contraste, escala de
  texto, os dez idiomas em DPI de 100%/150%/200% e um sistema limpo continuam obrigatórios para
  aceitação. Ainda é preciso inspecionar o pacote, imports e processos para confirmar o Runtime
  autocontido do Windows App SDK e a ausência do WebView2. Full Windows CI aplica o limite de EXE
  de 13 MiB (13.631.488 bytes); a medição final da versão está pendente. Não se afirma melhoria na
  inicialização nem na memória.
- Mantenha `pecofence-watchdog.exe` ao lado do aplicativo para recuperar os ícones da área de trabalho.
- A configuração fica em `%APPDATA%\PecoFence\workspace.v2.json`. Inicie com
  `--portable` para mantê-la em uma pasta `config` ao lado do executável.
- O novo formato não importa nem migra configurações antigas.
  Os arquivos existentes são preservados; crie um espaço de trabalho ou importe um documento compatível.
  Veja o [guia de atualização](../UPGRADING.md).
- O vidro usa o papel de parede estático. Ele não refrata outros aplicativos
  nem papéis de parede em vídeo.
- Caixas de diálogo do Windows e entradas de terceiros no menu do Explorador de Arquivos
  seguem o idioma do Windows.
- As versões portáteis não são assinadas. Se o Windows SmartScreen aparecer na primeira execução, escolha
  **Mais informações → Executar assim mesmo** somente se você confiar na origem da compilação.

[Guia da edição portátil](../PORTABLE.md) · [Guia de idiomas](../LOCALIZATION.md)

</details>

## Compile. Deixe do seu jeito.

O PecoFence usa a licença Apache 2.0, e contribuições são bem-vindas: de uma tradução mais precisa
a uma interação melhor na área de trabalho.

[Contribua](../../CONTRIBUTING.md) · [Melhore uma tradução](../LOCALIZATION.md) · [Guia de desenvolvimento](../DEVELOPMENT.md)

<details>
<summary><strong>Compilar a partir do código-fonte</strong></summary>

Instale o Rust stable e o Visual Studio Build Tools com a carga de trabalho C++ e o Windows SDK.
O Windows SDK é uma ferramenta de desenvolvimento, diferente do Windows App SDK Runtime incluído.
As compilações públicas usam apenas este repositório e registros públicos, incluindo
`crates/spm-contracts` (0.2.0); não exigem token privado nem checkout do SPM.
O backend opcional `Tinnci/spm` permanece privado e só é necessário para dados SPM
ao vivo, não para compilar ou usar os grupos normais da área de trabalho.
Ele não é distribuído com o PecoFence. Veja o [limite SPM](../SPM_BOUNDARY.md).

```powershell
cargo build --locked --release
```

Para gerar um ZIP portátil distribuível:

```powershell
./scripts/packaging/make-portable.ps1
```

O workspace está organizado em `crates/` para o aplicativo Rust, `locales/` para as traduções
e `scripts/` para verificação e empacotamento. A direção escolhida para Configurações é WinUI 3
nativo hospedado pelo Reactor, não uma interface de navegador.
O projeto de vídeo opcional em `extras/` é independente da compilação do aplicativo.

[Instruções de lançamento](../RELEASING.md) · [Estrutura do código](../DEVELOPMENT.md#architecture) · [Etapas de verificação](../VERIFICATION_GATES.md)

</details>

---

**Feito para uma área de trabalho à qual você gosta de voltar.**  
[Licença Apache 2.0](../../LICENSE) · [Avisos de terceiros](../../third_party/README.md)
