// <copyright file="SizeExtensionTests.cs" company="Rnwood.SmtpServer project contributors">
// Copyright (c) Rnwood.SmtpServer project contributors. All rights reserved.
// Licensed under the BSD license. See LICENSE.md file in the project root for full license information.
// </copyright>

using System.Threading.Tasks;
using Moq;
using Rnwood.SmtpServer.Extensions;
using Rnwood.SmtpServer.Verbs;
using Xunit;

namespace Rnwood.SmtpServer.Tests.Extensions;

/// <summary>
///     Defines the <see cref="SizeExtensionTests" />
/// </summary>
public class SizeExtensionTests
{
    [Theory]
    [InlineData("0", 0)]
    [InlineData("100", 100)]
    public async Task Size_WithinLimit_Accepted(string value, long expected)
    {
        TestMocks mocks = CreateMocks();

        await ProcessSize(mocks, value);

        Assert.Equal(expected, mocks.MessageBuilder.Object.DeclaredMessageSize);
    }

    [Theory]
    [InlineData("abc", StandardSmtpResponseCode.SyntaxErrorInCommandArguments)]
    [InlineData("-1", StandardSmtpResponseCode.SyntaxErrorInCommandArguments)]
    [InlineData("101", StandardSmtpResponseCode.ExceededStorageAllocation)]
    public async Task Size_InvalidOrOverLimit_Rejected(string value, StandardSmtpResponseCode expected)
    {
        TestMocks mocks = CreateMocks();

        SmtpServerException e = await Assert.ThrowsAsync<SmtpServerException>(() => ProcessSize(mocks, value));

        Assert.Equal((int)expected, e.SmtpResponse.Code);
    }

    private static TestMocks CreateMocks()
    {
        TestMocks mocks = new TestMocks();
        mocks.Connection.SetupGet(c => c.MailVerb).Returns(new MailVerb());
        mocks.Connection.SetupGet(c => c.CurrentMessage).Returns(mocks.MessageBuilder.Object);
        mocks.ServerOptions.Setup(o => o.GetMaximumMessageSize(It.IsAny<IConnection>())).ReturnsAsync(100L);
        new SizeExtension().CreateExtensionProcessor(mocks.Connection.Object);
        return mocks;
    }

    private static Task ProcessSize(TestMocks mocks, string value) =>
        mocks.Connection.Object.MailVerb.FromSubVerb.ParameterProcessorMap.Process(
            mocks.Connection.Object, new[] { "SIZE=" + value }, true);
}
