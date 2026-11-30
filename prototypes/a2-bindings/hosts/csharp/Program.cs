using System;
using Psc.A2;

var callback = new DoubleInput();
if (await ProbeApi.RunProbe(21, callback) != 42)
{
    throw new InvalidOperationException("callback result differs");
}

try
{
    await ProbeApi.RunProbe(-1, callback);
    throw new InvalidOperationException("Rust did not reject the negative input");
}
catch (ProbeException error) when (error.Message == "negative probe input")
{
    // The generated Rust exception and its message both crossed the boundary.
}

sealed class DoubleInput : ProbeCallback
{
    public int Transform(int value)
    {
        if (value != 21)
        {
            throw new InvalidOperationException("callback input differs");
        }
        return value * 2;
    }
}
