using System;
using Microsoft.UI.Dispatching;
using PSC;

namespace WinUiCheck;

/// <summary>Moves PSC's worker-thread events onto a WinUI 3 UI thread.</summary>
public sealed class StatusDispatch(DispatcherQueue queue, Action<StatusEvent> apply) : StatusListener
{
    public void StatusChanged(StatusEvent @event) => queue.TryEnqueue(() => apply(@event));
}
