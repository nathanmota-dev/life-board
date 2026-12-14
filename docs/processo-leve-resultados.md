# Processo leve: resultados do MVP

[← Plano](plano-processo-leve.md)

Medido em 2026-12-14, na sessão GNOME virtual (180 Hz, GPU real), com cópias iguais de um perfil real.
Máquina: Ubuntu, GNOME 50.1 (Wayland), GTX 1660. Como repetir:
[ferramentas de medição](../desktop/scripts/resident-benchmark/README.md).
Versão atual = AppImage 1.5.1. Tempos e RAM: mediana (pior caso). RAM = PSS somado de todos
os processos; não inclui a memória da placa de vídeo.

| Medida | Atual | MVP | Critério | Resultado |
| --- | --- | --- | --- | --- |
| RAM iniciando oculto | 191,9 MB (191,9) | 12,1 MB (12,1) | até 60 MB | passou |
| RAM 1 min após fechar a janela | 226,3 MB (227,0) | 15,8 MB (15,8) | até 60 MB | passou |
| RAM 10 min após fechar* | 223,9 MB | 17,7 MB | até 60 MB | passou |
| RAM com timer e janela fechada* | 225,1 MB | 17,7 MB | até 60 MB | passou |
| RAM ao fechar a janela durante o Pomodoro* | 308,0 MB | 17,7 MB | até 60 MB | passou |
| RAM com a janela aberta | 408,8 MB (409,3) | 401,3 MB (421,4) | até 5% acima | passou |
| Inicialização oculta, cache quente | 937 ms (975) | 127 ms (132) | não mais lenta | passou |
| Inicialização oculta, cache frio | 1035 ms (1090) | 137 ms (333) | não mais lenta | passou |
| Abrir pela bandeja, cache quente | 237 ms (837) | 608 ms (1633) | mediana até 1,5 s | passou |
| Abrir pela bandeja, cache frio | 477 ms (517) | 1806 ms (1833) | até 3 s | passou |
| Abrir pelo ícone, cache quente | 1686 ms (1892) | 1743 ms (1913) | até 0,3 s a mais | passou |
| Abrir pelo ícone, cache frio | 1918 ms (1969) | 1981 ms (2037) | até 0,3 s a mais | passou |
| CPU parado* | 2,97 ms/s | 0 ms/s | não maior | passou |
| CPU com timer* | 3,83 ms/s | 0,07 ms/s | não maior | passou |
| Crescimento do ciclo 1 ao 20* | 32,0 MB | 2,4 MB | até 5 MB | passou |

\* Uma amostra. Repetições: 10 nos tempos com cache quente, 5 com cache frio, 3 nas demais medidas
de RAM. O plano previa 3 em todas as medidas de RAM.

## O que piora

- Abrir pela bandeja: 0,24 s → 0,61 s na mediana. A primeira abertura depois de iniciar o app
  foi 0,84 s → 1,63 s, e com o cache descartado, 0,48 s → 1,81 s.
- O AppImage cresce de 132,7 para 140,6 MB.

## Checagens funcionais

Passaram: iniciar o timer pela bandeja sem janela; segunda execução abre a janela e sai com 0;
terceira não duplica; fechar encerra todo o Electron e o timer segue; a notificação de conclusão é
enviada; reabrir pela bandeja; sair com a janela aberta termina com 0, sem processos nem montagem.

## O que isto não valida

- Sessão real: foco ao abrir pela bandeja, ícone na dock, aparência da notificação, sensação de velocidade.
- Windows, macOS e DEB.
- O custo do que ficou de fora: som, atalho global, estatísticas, tradução, atualização, chaveiro
  e sincronia entre a tela Pomodoro e a bandeja. Parte disso vai aumentar a RAM do residente.
